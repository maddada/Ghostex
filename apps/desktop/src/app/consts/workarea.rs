use crate::app::consts::*;
use crate::prelude::*;

pub(crate) const COMMAND_PANE_CLOSE_AFTER_DONE_DELAY: Duration = Duration::from_secs(3 * 60);

/// CDXC:Workarea 2026-09-20 WHY:
/// The share of the workarea the Agents column keeps when a view is open. The 2026-09-19 screens draw
/// the chat column and the view panel at roughly 1 : 1.25, which is this ratio; the old 0.32 default
/// sized a one-terminal companion strip, not a whole chat.
pub(crate) const WORKAREA_SPLIT_DEFAULT_RATIO: f32 = 0.44;

/// The Agents column is a workspace pane tree, so it keeps the same minimum every workspace pane has.
pub(crate) const WORKAREA_AGENTS_COLUMN_MIN_WIDTH: f32 = PANE_RESIZE_MINIMUM_WIDTH;

/// CDXC:Workarea 2026-09-16 DECISION:
/// User: main panes in non-agent views, including Docs and Browser, have a minimum width of 455px.
/// The split ratio keeps it whenever the window has room (`workarea_split_ratio_for_span`), and a window too narrow for the docked sidebar beside both columns hides the sidebar first (CDXC:Workarea 2026-12-10 in sidebar_dispatch/sidebar_divider.rs). Narrower still, the panel shrinks below it rather than run past the window's edge.
pub(crate) const WORKAREA_VIEW_PANEL_MIN_WIDTH: f32 = 455.0;

/// The picker's two card columns at their widest, matching the mockup's `minmax(0, 250px)` grid.
pub(crate) const VIEW_PICKER_CONTENT_WIDTH: f32 = 508.0;

pub(crate) const VIEW_PICKER_CARD_GAP: f32 = 8.0;

/// CDXC:Workarea 2026-09-20 WHY:
/// A view panel can hold many tabs, but every awake view is a live CEF child view with its own
/// renderer process, so the cap is what stops six tabs from meaning six pages. Three is the active
/// tab plus the two the user most recently came from, which covers "edit, check the board, look at
/// the diff" without holding a fourth page open; the rest keep their tab, their lifecycle record and
/// their place in the strip and wake on click through the ordinary sleeping placeholder. The cap
/// counts every open view, extension views included, because an extension page costs the same.
pub(crate) const PROJECT_EDITOR_AWAKE_MODE_CAP: usize = 3;

/// CDXC:Workarea 2026-09-23 DECISION:
/// User: the views tab strip is 1px shorter than the work area header. The view panel's content, its rail and the strip's half of the header band all start and end at this height, so the panel moves up with it.
pub(crate) const WORKAREA_VIEW_TAB_STRIP_HEIGHT: f32 = WORKAREA_HEADER_HEIGHT - 1.0;

/// CDXC:Titlebar 2026-09-24 DECISION:
/// User: the bottom panel and side panel toggles stay in exactly the same spot whether the side panel is collapsed or expanded, at the collapsed position. The collapsed header ends the pair this gap short of its edge padding (the gap after it in the pinned group), so the view tab strip ends it the same gap short and drops it by the strip's 1px of lost height, and the Browser address bar under the strip ends its buttons the same distance in to stay lined up with them.
pub(crate) const WORKAREA_HEADER_PINNED_GAP: f32 = 2.0;

pub(crate) const WORKAREA_VIEW_TAB_HEIGHT: f32 = 26.0;

/// The work area header's session title size, which the view tab labels and the Files view's
/// header and disk notice text follow.
///
/// CDXC:Docs 2026-10-16 DECISION: User: "are all these same font size? pls make them all match "Main Coordinator" font size if not" (after "make the font size here match the font size of the buttons pls"). The breadcrumb's session title, every view tab label, the Files header's path and its Edited/Saved/Deleted marks, and every Files notice (the disk notice row over the file, and the messages shown in place of a file: Select a file, Loading file, a load error, opens in its own app, open as code) with their buttons all use this one size. Then: "please match the font size of the notice for file was editor and other notices that appear above the file content to chat title". Supersedes the same-day 12px Files header size.
pub(crate) const WORKAREA_HEADER_TITLE_TEXT_SIZE: f32 = 13.5;

pub(crate) const WORKAREA_VIEW_TAB_RADIUS: f32 =
    crate::app::window::native_modal_kit::UI_RADIUS_SMALL;

pub(crate) const WORKAREA_VIEW_TAB_HORIZONTAL_PADDING: f32 = 9.0;

pub(crate) const WORKAREA_VIEW_TAB_GAP: f32 = 2.0;

pub(crate) const WORKAREA_VIEW_TAB_ICON_SIZE: f32 = 13.0;

pub(crate) const WORKAREA_VIEW_TAB_CLOSE_SIZE: f32 = 16.0;

/// CDXC:Workarea 2026-12-27 DECISION:
/// User: "give the tabs sensical widith please like chrome does for browser so they all have same width pls". Every tab strip, in Flow, Classic, popups and the web build, gives all its tabs this one width; when they no longer fit they shrink together, equally, down to `WORKAREA_VIEW_TAB_LEAST_WIDTH`, and after that the strip scrolls. Closing tabs with the mouse keeps the widths until the pointer leaves the strip, so the next close button is under the pointer. A pinned tab is its icon alone. `helpers/even_tabs.rs` does it. Supersedes 2026-09-21, when view tabs were 160px and never shrank, and Flow's tabs, which were as wide as their titles.
pub(crate) const WORKAREA_VIEW_TAB_WIDTH: f32 = 200.0;

/// Its icon, a few letters, and the dot or the close button.
pub(crate) const WORKAREA_VIEW_TAB_LEAST_WIDTH: f32 = 100.0;

pub(crate) const WORKAREA_VIEW_TAB_PINNED_WIDTH: f32 = 32.0;

pub(crate) const PROJECT_EDITOR_AUTO_SLEEP_POLICY_POLL_INTERVAL: Duration = Duration::from_secs(2);

/*
CDXC:Navigation 2026-07-29:
Rapid sidebar clicking across projects used to stack one complete project
switch per click. Each switch parks the outgoing Agents model and destroys the
whole process-local runtime graph (terminal runtimes, Ghostty/engine surfaces,
command pane, browser surfaces), and every superseded switch also
throws away the attach round trip it had already started. Project switches are
therefore coalesced leading-edge + trailing-debounce: the first request runs
immediately so a single click never gets slower, and requests that arrive while
that switch is still settling collapse into one trailing replay of the latest
authoritative request per bridge kind. Requests targeting the project that is
already active are never coalesced; those are intra-project session focus
changes and stay instant.
*/
pub(crate) const GPUI_PROJECT_SWITCH_SETTLE_WINDOW: Duration = Duration::from_millis(350);

pub(crate) const WORKSPACE_RENAME_COMMAND_MOUNT_RETRY_LIMIT: usize = 80;

pub(crate) const WORKSPACE_RENAME_COMMAND_MOUNT_RETRY_INTERVAL: Duration =
    Duration::from_millis(100);

// macOS AUTO_SUBMIT_STAGED_RENAME_DELAY_MS parity (native/sidebar/native-sidebar.tsx).
pub(crate) const WORKSPACE_RENAME_COMMAND_SUBMIT_DELAY: Duration = Duration::from_millis(1_000);

/*
CDXC:SessionTitles 2026-08-26:
gxserver's measured clear-burst law, mirrored for the local rename command
(`build_agent_tui_clear_input` in server/src/session_chat_send/input_bytes.rs): kill toward
the start (Ctrl+U) 2 * (lines + slack) - 1 times, then the same count toward the
end (Ctrl+K). One Ctrl+U kills exactly ONE logical line, which is why the single
kill this path used to send left a multi-line draft in the composer with the
rename glued onto its remains. The rename command is one logical line, so with
gxserver's 8-line slack the count is 2 * (1 + 8) - 1 = 17 — the same overshoot
bias gxserver takes, because the draft's real line count is unknowable from
here.
*/
pub(crate) const WORKSPACE_RENAME_COMMAND_CLEAR_REPETITIONS: usize = 17;

/*
CDXC:Workarea 2026-06-29-00:02:
Source, Kanban, Automate, and Manage no longer keep sidebar readiness/proof stores beside the direct runtime gates. Source placeholder copy comes from the app-owned code-server launch state, while real Source/Kanban/Automate/Manage replacement is authorized only by `project_workarea_runtime_url_for_slot` plus an owned normal-layout CEF surface.

CDXC:Workarea 2026-06-29-00:15:
Owned Source/Kanban/Automate/Manage CEF surfaces must also match the current direct runtime URL identity before reuse or visibility. A valid URL for a different active project is not authority to keep a stale slot-owned surface alive.
*/
pub(crate) const SOURCE_CODE_SERVER_EDITOR_HOST: &str = "127.0.0.1";

/*
CDXC:CodeEditor 2026-06-28-04:05:
GPUI Source must not bind the macOS app's 3775 listener or share its code-server
profile. The macOS header click lag was caused by a GPUI-owned 3775 listener, so
GPUI owns a separate localhost port and storage name while keeping all project
URLs derived from the strict in-memory sidebar snapshot.
*/
pub(crate) const SOURCE_CODE_SERVER_EDITOR_PORT: u16 = 3777;

pub(crate) const SOURCE_CODE_SERVER_COMPONENT_NAME: &str = "code-server";

pub(crate) const SOURCE_CODE_VIEW_TAB_HIDDEN_SETTINGS_KEY: &str = "codeViewTabHidden";

pub(crate) const BROWSER_VIEW_TAB_HIDDEN_SETTINGS_KEY: &str = "browserViewTabHidden";

pub(crate) const KANBAN_VIEW_TAB_HIDDEN_SETTINGS_KEY: &str = "kanbanViewTabHidden";

pub(crate) const AUTOMATE_VIEW_TAB_HIDDEN_SETTINGS_KEY: &str = "automateViewTabHidden";

pub(crate) const BOTS_HIDDEN_SETTINGS_KEY: &str = "botsHidden";

pub(crate) const BOT_AUTOMATIONS_HIDDEN_SETTINGS_KEY: &str = "botAutomationsHidden";

pub(crate) const DOCS_VIEW_TAB_HIDDEN_SETTINGS_KEY: &str = "docsViewTabHidden";
pub(crate) const CHANGES_VIEW_TAB_HIDDEN_SETTINGS_KEY: &str = "changesViewTabHidden";
/// CDXC:WorkMode 2026-12-28 DECISION: User, of the views of New pane: "have x button i need to click twice to disable a view". So Issues has a switch as every other view has. It hides only the view: Issues Workflow itself still has none (CDXC:WorkMode 2026-10-24 in packages/settings-catalog/src/data/defaults.rs), and a ticket's chip opens its page in the Browser then.
pub(crate) const ISSUES_VIEW_TAB_HIDDEN_SETTINGS_KEY: &str = "issuesViewTabHidden";

pub(crate) const TERMINAL_VIEW_TAB_HIDDEN_SETTINGS_KEY: &str = "terminalViewTabHidden";

pub(crate) const NOTIFICATIONS_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY: &str =
    "notificationsTitlebarButtonHidden";

pub(crate) const HELP_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY: &str = "helpTitlebarButtonHidden";

pub(crate) const RESOURCES_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY: &str =
    "resourcesTitlebarButtonHidden";

pub(crate) const DEV_SERVERS_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY: &str =
    "devServersTitlebarButtonHidden";

pub(crate) const EXTENSIONS_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY: &str =
    "extensionsTitlebarButtonHidden";

pub(crate) const GIT_ACTIONS_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY: &str =
    "gitActionsTitlebarButtonHidden";

pub(crate) const WORK_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY: &str = "workTitlebarButtonHidden";

pub(crate) const SOURCE_CODE_SERVER_INSTALL_PROMPT: &str = "The VS Code IDE component is a 150mb optional install (one-time).\nWould you like to install it?";

/// CDXC:CodeEditor 2026-09-13 SEE-ALSO:
/// Match .dependencies/code-server/.node-version and its package.json engines: on-demand installation and Windows/WSL launches validate the bundled runtime against this major.
pub(crate) const SOURCE_CODE_SERVER_DEFAULT_NODE_MAJOR: u64 = 24;

pub(crate) const SOURCE_CODE_SERVER_LOADING_PLACEHOLDER_DELAY: Duration = Duration::from_secs(3);

pub(crate) const SOURCE_CODE_SERVER_STARTUP_TIMEOUT: Duration = Duration::from_secs(7);

/// CDXC:CodeEditor 2026-12-01 WHY (GitHub #928):
/// A launch that never answered left the Code view on its skeleton for good, and Reload and every
/// later visit waited on that same launch. After this long the view shows the failure with Retry.
/// The budget covers the slowest legitimate start: a remote's checks, packing the editor and its
/// up to three-minute upload, then the editor's own start.
pub(crate) const SOURCE_CODE_SERVER_LAUNCH_GIVE_UP: Duration = Duration::from_secs(300);
pub(crate) const SOURCE_CODE_SERVER_LOCAL_LAUNCH_GIVE_UP: Duration = Duration::from_secs(90);

pub(crate) const SOURCE_CODE_SERVER_REMOTE_PLATFORM_UNKNOWN_MESSAGE: &str = "Ghostex couldn’t find out which system the remote computer runs, so VS Code can’t start there. Check the connection, then Retry.";

pub(crate) const SOURCE_CODE_SERVER_PORT_BUSY_WAIT_INTERVAL: Duration = Duration::from_secs(2);

pub(crate) const SOURCE_CODE_SERVER_HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// CDXC:CodeEditor 2026-12-30 DECISION:
/// User (Q3941): keep the local single-process `code-server` warm for 10 minutes after the last VS Code pane closes instead of stopping immediately or pre-starting at launch, so reopens answer in milliseconds (~142 MB RAM, 0% idle CPU) before it stops automatically.
pub(crate) const SOURCE_CODE_SERVER_WARM_KEEP_ALIVE: Duration = Duration::from_secs(10 * 60);

/// CDXC:CodeEditor 2026-10-19 WHY:
/// The editor another computer starts on this one over SSH has its own profile (`code-server/runtime`), so it gets its own port. It shared 3777 with this computer's own Code view: a remote editor, live or left behind by a dropped SSH connection, held the port and every local Source open failed with "VS Code didn't start in time" (a Windows PC, 2026-10-19), and a remote client could tunnel into the local editor's profile instead of its own.
pub(crate) const SOURCE_CODE_SERVER_REMOTE_PORT: u16 = 3779;

pub(crate) const SOURCE_CODE_SERVER_TUNNEL_PORT_MIN: u16 = 43_000;

pub(crate) const SOURCE_CODE_SERVER_TUNNEL_PORT_MAX: u16 = 43_999;

pub(crate) const SOURCE_CODE_SERVER_TUNNEL_ATTEMPTS: usize = 24;

pub(crate) const COMMAND_PANE_GROUP_FOCUSED_BORDER_WIDTH: u8 = 1;

pub(crate) const COMMAND_PANE_GROUP_INACTIVE_BORDER_WIDTH: u8 = 2;
