use crate::data::*;
use crate::json::opt;
use crate::json::J;
use crate::rows::{option, row, section, Section, SettingOption};

pub(crate) fn session_cards() -> Section {
    section(
        "sessionCards",
        "Session Cards",
        vec![
            // CDXC:Sessions 2026-05-15-19:46:
            // Settings must not expose the card-hotkey visibility row; session-card shortcut visibility is no longer configurable from the modal.
            row("sessionCardHoverButtons", "Session hover buttons (click to toggle, drag to reorder)", "Buttons a session card shows when you hover it in the Project sidebar. Click an icon to turn it on or off; drag icons to reorder them. Buttons to the right of the chevron always show, buttons to its left hide until the chevron is clicked. By default only Close is shown on hover. The button beside the strip copies the Unified sidebar's. Shown while the Project sidebar is selected."),
            row("unifiedSessionCardHoverButtons", "Session hover buttons (click to toggle, drag to reorder)", "Buttons a session card shows when you hover it in the Unified sidebar, which keeps its own strip. Click an icon to turn it on or off; drag icons to reorder them. Buttons to the right of the chevron always show, buttons to its left hide until the chevron is clicked, and opening the chevron opens it on every card. By default the strip is Tag, Sleep, chevron, Snooze, Park, Close. The button beside the strip copies the Project sidebar's. Shown while the Unified sidebar is selected."),
            row("titleSessionsByBranch", "Title sessions by their branch", "Name a session after the branch it works on, without your name and the ticket number (yahia/spx-1245-copy-link shows as copy-link), until you rename it yourself. Sessions on main keep their own title."),
            row("offerCleanupWhenPrMerges", "Offer Clean up when a PR merges", "When a session's pull request is merged, its card asks once whether to clean up (remove the session's worktree and park the session; a worktree with uncommitted changes is kept) or keep it."),
            row("showSessionCardHoverButtonsInContextMenu", "Hover buttons also in context menu", "Also list the enabled hover buttons in the session right-click menu, in their usual place in the menu. Close is never listed while it is on the card. Turn off to leave every button out of the menu once it is on the card."),
        ],
    )
}

/// What switching Spaces does, on Sessions while Spaces is on; the Spaces switch, its star
/// and its tint are on the Sidebar page (CDXC:Spaces 2026-12-07 DECISION in spaces.rs).
pub(crate) fn spaces() -> Section {
    section(
        "spaces",
        "Spaces",
        vec![
            row("sidebarSpaceSwitchBehavior", "When switching to a Space", "Reopen the session you last had open in a Space when you switch to it, in the view its project was in. Shown while Spaces is on.").options(SIDEBAR_SPACE_SWITCH_BEHAVIOR_OPTIONS),
            row("sidebarSpaceFollowActiveSession", "Switch Space when opening a session from another Space", "Switch the selected Space to the one that owns a session you open from outside it, such as through Back/Forward or the Sessions search. Shown while Spaces is on."),
        ],
    )
}

/// Settings > Sidebar: every setting that changes how the sidebar looks, shown beside a preview of
/// it (apps/desktop settings_modal/tabs/general/sidebar_look/).
///
/// CDXC:Settings 2026-12-07 DECISION:
/// User (#1353): "i want to have a page like the experience once called \"Sidebar\" which lets the user just customize how their sidebar looks with example thread shown and transitions between enabling/disabling something it should have all the settings shown there in the preview on the left". The look rows left Sidebar & Sessions for this page (Preset, Sidebar layout, Card details, Highlight unanswered questions, Bold coordinator title, Session links and the computer icon rows), so each shows once; the page adds New session button and Always show new session on headers.
pub(crate) fn sidebar_look() -> Section {
    section(
        "sidebarLook",
        "Sidebar look",
        vec![
            row("sidebarSettingsPreset", "Preset", "Apply a sidebar UI preset or show Custom when controlled settings diverge.").options_of(SIDEBAR_SETTINGS_PRESETS, "label", "id").options(&[opt("Custom", "custom")]),
            row("sidebarView", "Sidebar", "Project sidebar lists each project with its sessions under it. Unified sidebar shows every session in one list, with the ones that need you on top. Both show every connected computer together unless Computers is set to A tab each.").options(SIDEBAR_VIEW_OPTIONS),
            row("groupSessionsByTags", "Group sessions by tags", "Group the Unified sidebar by the Session Tags order: Needs you, Question, Error, Finished (not yet read), Working and Idle, across every project, with Drafts and Pinned above the groups and Snoozed and Parked below. Change the order in Session Tags, on a computer or on the phone. Also in the sidebar's Sort & Filter menu. Shown while the Unified sidebar is selected."),
            row("unifiedGroupByProject", "Group by project", "Put every machine's sessions of one repository under one header, with its Moving, Snoozed and Parked sections inside it. Drag the headers to arrange them. Drafts stay above the groups. While Group sessions by tags is on, each group lists its sessions under their projects' headings instead, and Pinned, Snoozed and Parked stay above and below the groups. Also in the sidebar's Sort & Filter menu. Shown while the Unified sidebar is selected."),
            row("unifiedWorkingSection", "Group busy sessions in a Moving section", "In the Unified sidebar, move sessions whose agent is currently working (or running background tasks) into a collapsible Moving section at the bottom, so the top stays focused on sessions that need you. They jump back up when done or waiting for you. Not shown while Group sessions by tags is on, which lists them in its Working group; the setting is kept. Shown while the Unified sidebar is selected."),
            // CDXC:Sidebar 2026-11-17 DECISION in gx-core unified_sidebar/build.rs `unified_session_cmp`: Recent activity by default.
            row("unifiedSessionOrder", "Session order", "Order the Unified sidebar's sessions by recent activity (a session moves to the top when you send it a message and when it finishes or needs you), alphabetically by title, or by when each was created, newest first. Alphabetical and Created never move a session when it works or finishes; turn off the Moving section too for a list that never moves. Pinned sessions follow Pinned order. Applies to the phone too. Also in the sidebar's Sort & Filter menu. Shown while the Unified sidebar is selected.").options(UNIFIED_SESSION_ORDER_OPTIONS),
            // CDXC:Sidebar 2026-12-10 DECISION in apps/desktop native_sidebar/unified/cards.rs (#1548): off by default.
            row("unifiedOneLineCards", "One-line cards", "Show each session in the Unified sidebar on one line: its agent icon, title and status or last active time. Off: cards also show the project on a line above the title and the branch on a line below it. Pointing at a card still shows its project and branch. Shown while the Unified sidebar is selected."),
            // CDXC:Sidebar 2026-12-24 DECISION in apps/desktop sidebar_rail/closed.rs.
            row("sidebarWhenClosed", "When the sidebar is closed", "Hide the sidebar fully (the default), or keep a narrow column of your projects beside the icons. Also in the menu that opens when you right-click Toggle sidebar.").options(SIDEBAR_WHEN_CLOSED_OPTIONS),
            // CDXC:Sidebar 2027-01-01 DECISION in apps/desktop sidebar_rail/pinned_open.rs.
            row("sidebarRailKeepOpen", "Keep the icon rail open", "The column of icons at the window's left edge. Off: it hides, and touching the left edge slides it in beside the sidebar until the pointer leaves. Also the pin at the top of the sidebar."),
            row("sidebarSeparateByMachine", "Computers", "One list (the default): every connected computer in one list, where a project on several computers is one entry with the sessions of all of them, and Spaces and project groups are shared by all of them. A tab each: one computer at a time, each with its own tab, project list and Spaces."),
            // CDXC:RemoteMachines 2026-11-09 DECISION in gx-core sidebar_view/merged.rs: on by default.
            row("sidebarMergeRepositoryCopies", "Merge copies of the same repository", "Show two folders on this computer that are copies of the same repository (the same git remote, opened at the same folder inside it) as one project, with the sessions of both. Turn off to give each folder its own project with only its own sessions. Copies on different computers are one project either way. The phone follows this. Shown while Computers is set to One list."),
            row("groupWorkingSessions", "Group working sessions", "Move sessions into a collapsed Working section under their project while their agent works; they return to Sessions when it stops or needs you. Also in the sidebar's Sort & Filter menu."),
            row("sidebarHideProjectsWithoutSessions", "Hide projects without sessions", "Leave projects with no sessions out of the Project sidebar, whatever state a session is in; the open project always stays, and a Show all projects row at the end of the list brings them back. Also in the sidebar's Sort & Filter menu."),
            // CDXC:Sidebar 2026-12-03 SEE-ALSO: gx-core sidebar_view/ordering.rs; Recent activity by default.
            row("projectSessionOrder", "Session order (Project sidebar)", "Manual, the default, keeps the Project sidebar's Working and Sessions sections in the order you drag sessions into: a new session goes to the top when you send its first message, and after that only dragging moves it. Or order them by recent activity (a session moves up when it needs you, starts working or you send it a message), alphabetically by title, or by when each was created, newest first. Alphabetical and Created never move a session when it works, finishes or you open it. Switching to Manual starts from the order the list shows at that moment. With Group working sessions on, a session still moves between Working and Sessions when it starts or stops working; the order within each section stays fixed. Pinned, Drafts, Parked and Snoozed sessions keep their own order. Applies to the phone too. Also in the sidebar's Sort & Filter menu. Shown while the Project sidebar is selected.").options(PROJECT_SESSION_ORDER_OPTIONS),
            // CDXC:RemoteMachines 2026-11-15 DECISION in gx-core sidebar_view/merged.rs: an advanced row, off by default.
            row("sidebarHideDisconnectedMachines", "Hide sessions and projects from computers that aren't connected", "Leave a computer that isn't connected out of the Project sidebar: its sessions leave every project, and a project only it has is hidden. They come back when it reconnects. Off: its last sessions stay, faded. The Unified sidebar always leaves it out. The phone follows this. Shown while Computers is set to One list."),
            row("sidebarSpacesEnabled", "Spaces", "Group projects into Spaces and switch between them from a row of icons at the top of the sidebar, or by swiping. Spaces starts off on new installs. Turning it off keeps your saved Spaces."),
            row("sidebarActiveProjects", "Show the Active projects star in the Spaces bar", "Add a star tab at the start of the Spaces bar that pulls together every project you are currently working on across all Spaces (any project with a busy session, one that started waiting for you in the last 24 hours, or used in the last 8 hours), so you can switch between them without changing Spaces. Right-click the star to hide it."),
            row("sidebarSpaceTint", "Tint the app with the Space's colour", "Give the sidebar, the top of the window and the selected rows a soft wash of the selected Space's colour, so you can see at a glance which Space you are in. Text keeps its colour. Shown while Spaces is on."),
            // CDXC:Projects 2026-12-30 DECISION in apps/desktop native_sidebar/header_click.rs: on by default.
            row("sidebarProjectClickOpens", "Click a project to open it", "The first click on a project brings back its chats as you left them, and a second click folds or unfolds it. The arrow beside its name folds and unfolds right away. Turn off to fold and unfold with every click. GBots always open first."),
            // CDXC:Sidebar 2026-12-07 DECISION in apps/desktop native_sidebar/new_session_row.rs (#1353): on by default.
            row("sidebarShowNewSessionButton", "New session button", "Show the wide New session button at the top of the sidebar. It starts a chat in the project you have open. Turn off to start sessions from each project's header instead; Cmd+N (Ctrl+N on Windows and Linux) still starts one."),
            // CDXC:Sidebar 2026-12-07 DECISION in apps/desktop native_sidebar/project_header.rs (#1353): off by default.
            row("sidebarHeaderNewSessionAlwaysShown", "Always show new session on headers", "Keep the new chat button and its menu on every project and group header, not only while you point at the header, so a new session starts where you click."),
            // CDXC:Settings 2026-10-29 DECISION (cleanup Q13): the six card-detail switches are one Card
            // details row of chips in Settings; each chip still writes its own key. Q14: the tab strip's
            // Hide New Terminal / New Browser Tab rows are gone with the old tab strip, and Q18: Show Menu
            // Bar Session Indicators is gone (the macOS menu bar item is always on; remove it from the menu bar itself).
            row("showProjectIcons", "Card details: project icons", "Show project artwork or a square with the project’s first letter beside project names."),
            // CDXC:Settings 2026-06-30-22:22:
            // Search metadata follows the visible row order: preset-controlled rows
            // sit immediately after Preset, before independent sidebar sizing and
            // placement controls.
            row("hideSessionAgentIconUntilHover", "Card details: agent icon", "Hide session agent icons until a session row is hovered."),
            row("hideLastActiveTimeOnSessionCards", "Card details: last active time", "Hide Last Active timestamps from session-card title rows."),
            row("hideProjectHeaderDiffStats", "Card details: project git stats", "Hide +added/-removed line counts in sidebar project rows."),
            row("showProjectEditorDiffFileCount", "Card details: changed-file count", "Show changed-file counts in sidebar project row git stats."),
            // Wording Q28: moved here from the Editor section of Files & Links.
            row("showUntrackedProjectDiffWhenNoTrackedChanges", "Card details: untracked lines", "Count untracked lines in a project's git stats when the tracked diff is +0 -0 (prompts like Starship ignore untracked lines)."),
            row("highlightPendingQuestions", "Highlight unanswered questions", "Give sessions with a detected unanswered question a soft pink background, including while the agent keeps working. Currently supports Codex asynchronous questions."),
            row("sessionsBoldCoordinatorTitle", "Bold coordinator title", "Draw each coordinator's title in bold in the sidebar. Off, a coordinator stands apart from its threads by its crown, its brighter title and its threads' dimmer titles."),
            row("showCoordinatorLinks", "Show links on coordinator sessions", "Show pull request badges, issues, the Links popover, chat pill and Link to menu on coordinators. Their worker threads keep their own links either way."),
            row("sidebarSessionLinks", "Session links in the sidebar", "How a session card shows the pull requests, issues and Linear tickets it is linked to. Always: a line of them under every card that has any. Selected session: that line only under the session you have open. Badge: the number of one link on the card, with + and how many more there are, coloured by the most pressing one, grey once all are merged or closed. Open work only: a line of the ones still open, none once they are all merged or closed. Badge while open: the badge, gone once they are all merged or closed. Hovering a card with links shows them all in a card beside the sidebar, except with Off, which shows nothing: they are then under Links in the session's right-click menu and in its chat.").options(SIDEBAR_SESSION_LINKS_OPTIONS),
            // CDXC:RemoteMachines 2026-11-22 DECISION in apps/desktop native_sidebar/computer_mark.rs: on by default.
            row("hideComputerIconUntilHover", "Show computer icons only on hover", "Hide each computer's icon on sidebar project and session rows until you point at the row. Turn off to always show computer icons on rows while more than one computer is connected."),
            // CDXC:RemoteMachines 2026-11-20 DECISION in apps/desktop native_sidebar/computer_mark.rs: on by default.
            row("markComputerYouAreOn", "Mark the computer you're on", "Show a small faint dot under the icon of the computer you're on, like the macOS Dock's, wherever computer icons show (the sidebar's computer tiles, session rows and project headers, the chat's where pill, Session details and Settings > Devices), while another computer is connected. Turn off to show none."),
            // CDXC:Sidebar 2026-12-07 DECISION in gx-core sidebar_view/inputs.rs: a Power User Flag, off by default.
            row("allowSubprojectSessionGroups", "Allow subproject session groups", "Let a session's menu put it in a group of sessions inside its project (Move to New Group, Move to Group). Off: those rows are gone; sessions already in a group stay there, and their menu offers Remove from Group."),
            // CDXC:Settings 2026-12-08 DECISION (in apps/desktop settings_modal/tabs/general/sidebar_look/page.rs): Session tooltips, its delay and the two Dim rows moved here from Sessions.
            row("showSidebarSessionTooltips", "Session tooltips", "Show a tooltip with the full session name when you hover a session in the sidebar. Turn off to show none; other sidebar tooltips stay."),
            row("sidebarTooltipDelayMs", "Session tooltips delay (set with Session tooltips)", "Set how long sidebar hover labels wait before appearing. Set to 0 to show them immediately."),
            row("dimSleepingSessions", "Dim sleeping sessions", "Fade sleeping sessions in the sidebar so they stand apart from awake ones."),
            row("dimInactiveProjects", "Dim inactive projects", "Fade a project in the sidebar when all its sessions are asleep or closed, none is working and none waits on you, so projects you are not using stand apart. A project with no sessions counts as inactive."),
        ],
    )
}

pub(crate) fn sidebar() -> Section {
    section(
        "sidebar",
        "Sidebar",
        vec![
            // CDXC:Settings 2026-10-29 DECISION (wording Q23): shown as the switch Remember sidebar per view; Same in every view is off, Remembered per view is on.
            row("sidebarVisibilityMemory", "Remember sidebar per view", "Off: hiding the sidebar hides it everywhere. On: Agents and the wide views (Browser, VS Code, Files and other side views) each keep their own open or hidden sidebar; the Commands pane follows the same split.").options(SIDEBAR_VISIBILITY_MEMORY_OPTIONS),
            // CDXC:Worktrees 2026-11-06 DECISION in gx-core sidebar_view/worktree_fold.rs: on by default, an advanced row.
            row("worktreeSessionsInProject", "Worktree sessions", "In their repository: a session started in a worktree is listed under its repository's project, with the worktree's branch on its row; the session still works in the worktree's folder. Own project: each worktree shows as its own project under its repository. Shown while the Project sidebar is selected."),
            // CDXC:Sidebar 2026-11-07 DECISION in gx-core sidebar_view/inputs.rs: an advanced row, Manual by default.
            row("pinnedSessionOrder", "Pinned order", "Keep pinned sessions in the order you drag them into, or put the pinned session that came back to you last (started, sent a message, or finished a turn) first. With Most recently updated, pinned sessions can't be dragged to rearrange them. Applies to both sidebars and the phone. Also in the sidebar's Sort & Filter menu.").options(PINNED_SESSION_ORDER_OPTIONS),
            row("createSessionOnSidebarDoubleClick", "Double-click empty sidebar space to create a session", "Create a session from empty sidebar space."),
            // CDXC:Settings 2026-11-11 DECISION in apps/desktop settings_modal/model.rs (`RailTier`, Q2511): moved here from Chat; it closes sessions in the sidebar's list.
            row("closeEmptySessionsOnNew", "Close empty sessions when starting a new one", "When you start a new session, close this project's other sessions that have nothing typed, drafted or queued. Only applies when Chat is the default view for that agent; with Terminal it never runs."),
            // CDXC:Sessions 2026-12-07 DECISION in packages/gx-core/src/sidebar_actions/close_confirm.rs: a Power User Flag, Smart by default.
            row("confirmSessionClose", "Confirm before closing a session", "Smart asks only when a session is busy (working, waiting for your answer, running background work) or is a coordinator. Always asks for every session, idle ones too, so a stray click on Close never closes one. Never closes at once, and a menu's Close then skips its \"Are you sure?\" too. Covers a row's Close button, a menu's Close rows, Close Inactive, a tab's close button and the close shortcut.").options(CONFIRM_SESSION_CLOSE_OPTIONS),
            row("enableSessionParking", "Enable session parking", "Move deferred sessions into a collapsible Parked section at the bottom of the sidebar."),
            row("sleepSessionWhenParking", "Sleep session when parking", "Sleep a session automatically when it is moved into the Parked section."),
            // CDXC:Sessions 2026-12-03 DECISION in server/src/server/session_auto_park.rs.
            row("autoParkIdleSessions", "Park idle sessions after", "Move a session to Parked when nothing has happened in it for this long. Never a session that is working or waiting for you, pinned, snoozed, or a coordinator's.").options(AUTO_PARK_IDLE_OPTIONS),
            row("autoParkWhenPullRequestMerges", "Park a session when its pull request merges", "Move a session to Parked when the pull request shown on its row is merged."),
            row("showTagMenuWhenParking", "Ask for a tag when parking or snoozing", "Open the Tag as menu when a session is parked or snoozed so it can be tagged right away."),
            row("unparkAfterSendingMessage", "Unpark after sending a message", "Move a parked session out of the Parked section when you send it a message."),
            row("renameSessionOnDoubleClick", "Double-click session cards to rename", "Makes clicking on a session respond a bit slower so we can detect the double click"),
        ],
    )
}

pub(crate) fn sidebar_tags() -> Section {
    section(
        "sidebarTags",
        "Session Tags",
        vec![
            row("sidebarSessionTagListItems", "Tag filter list", "Add your own tags, then reorder, hide, disable, or delete tags and their separators for the sidebar and the Tag as menu. While Group sessions by tags is on, the list also holds the six status entries (Needs you, Question, Error, Finished (not yet read), Working and Idle), which follow each agent and are never offered in Tag as; the first enabled entry that applies sets a session's group.").option_list(tag_list_item_options()).options(&[opt("Hide tag", "hide"), opt("Disable tag", "disable"), opt("Reorder tags", "reorder")]),
        ],
    )
}

/// `getSidebarSessionTagListItemLabel` over the default tag list: a status entry's or a tag's
/// label, "No tag", or "Separator".
fn tag_list_item_options() -> Vec<SettingOption> {
    DEFAULT_SIDEBAR_SESSION_TAG_LIST_ITEMS
        .as_array()
        .iter()
        .map(|item| {
            let id = item.get("id").and_then(J::as_str).unwrap_or_default();
            let label = match item.get("type").and_then(J::as_str) {
                Some("status") => SIDEBAR_SESSION_STATUS_OPTIONS
                    .iter()
                    .find(|option| option.value == id)
                    .map_or(id, |option| option.label),
                Some("tag") => {
                    let tag = item.get("tag").and_then(J::as_str).unwrap_or_default();
                    SIDEBAR_SESSION_TAG_OPTIONS
                        .iter()
                        .find(|option| option.value == tag)
                        .map_or(tag, |option| option.label)
                }
                Some("untagged") => "No tag",
                _ => "Separator",
            };
            option(label, id)
        })
        .collect()
}
