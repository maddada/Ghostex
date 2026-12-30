# Ghostex features

Compact companion to `ghostex guide settings` (generated), `ghostex guide hotkeys` (generated), and `ghostex guide connectors`. For exhaustive CLI flags run `ghostex <command> --help`; for all settings keys run `ghostex settings list`.

- **Turning features on/off**: Many optional features and views live in **Settings > Extensions** and are off by default. Turn them on there or with `ghostex features on <name>` (asks the user to approve) / `ghostex features off <name>` (immediate).
- **Power User Flags**: Less-common rows live in **Power User Flags** at the bottom of a Settings page in a closed fold (on the Terminal page that fold is called **Customize the terminal**); Settings search finds them too.
- **Settings pages**: The list on the left of Settings leaves out pages about things that aren't turned on or set up: extensions that are off, and **Dictation**, **Voice Agent**, **Media Gen**, **Autopilot**, **Secrets**, **Computer Use**, **Grok Bot**, **Remote screen**, **Sync**, **Share Links**, **Storage**, **Broadcast Mode** and **Debugging** until they are used or one of their settings is changed. Settings search finds every page, **Settings > Extensions > More settings** (at the end of Staff picks and Built-in) opens the ones not listed, and `ghostex settings open --tab <id>` opens any page. The page of an extension that is off has a **Turn on** button.
- **Settings on another computer**: With several computers connected, the title of every Settings page names the computer it changes ("Accounts on Studio Mac"). On pages that can change another computer the name is a list: pick one, and the other pages follow until Settings closes; **Back to this computer** is beside it. Settings always opens on this computer, except from a button that fixes something on another one (a sign-in or an update there). Pages that say **All your computers** follow **Settings > Sync**, and **Only here** means only the computer you sit at. While the picked computer can't be reached its page stays and nothing on it can be changed.
- **Hotkeys page**: **Settings > Hotkeys** opens with the 25 most used and every hotkey the user changed (**Most used**). The other categories are listed under **Hotkeys** in the Settings sidebar, each with its own hotkeys, and search looks through all of them.
- **Settings writes**: `ghostex settings set <key> <value>` saves through the running desktop app (or directly via `gxserver` on headless computers).
- **Menus & hotkeys**: Right-click and `⋯` menus (not the rail's `⋯`) show single-letter mnemonics on the right (`S` Snooze, `D` Dismiss, `A` Approve, `R` Rename, `C` Copy); they never skip confirmations. A hotkey with `Ctrl`, `Alt`, `Shift` or `Cmd` shows on the row you point at or reach with the arrow keys. Hotkeys render side-by-side without `+`.

---

## Views (tabs in the view panel)

Project-scoped side panel beside your agent sessions. Each project remembers its open tabs, split width, and open/closed state.

- **Open / enable**: Toggle panel with `Cmd+Option+B` (`toggleViewPanel`) or the header toggle; expand over sessions with `Cmd+Ctrl+E`, expand fully with `Cmd+Ctrl+Shift+E`, or pop the whole panel out with the header button. Empty panel shows **Open a view** (single-letter keys: `C` VS Code, `B` Browser, `K` Beads, `U` Automate, `D` Files, `G` Changes, `T` Terminal, `W` Issues, `V` Canvas, `S` Storybook). Switch tabs with `Option/Alt+1–9`.
  - **On by default**: Files, Changes, Browser, Automate, Linear and GitHub (on GitHub repos), Terminal, and Issues once a Linear key, Jira or `gh` is set up.
  - **Off by default** (**Settings > Extensions > Views** or `ghostex features on <name>`): **VS Code**, **Beads**, **Sentry**, **Figma**, **Vercel**, **Supabase**, **GitHub Actions**, **PostHog**, **Custom Website**. **Jira**, **Storybook** and **Canvas** are off on new installs too; an install that had them keeps them (Storybook only when the project has one).
  - **Turn one off**: point at its card in **Open a view** and click the **x** at its top right twice (keyboard: arrow keys, `Delete`, `Enter`). It is the same switch as in **Settings > Extensions > Views**, where **Views** under the cards leads: off for every project on this computer, in Classic and in Ghostex Flow. Nothing is deleted, and the notice has **Undo**.
- **Built-in views**:
  - **Agents**: The session grid. Split panes by dragging sidebar rows onto pane edges (`Cmd+D` / `Option+Shift+D`); `Cmd+N` opens a one-click chat draft with the setup bar above the box, in Classic and Ghostex Flow (project, where it starts and branch at the left, computer at the right; click one to change it, or `Option+O` project, `Option+W` folder/worktree/Cloud Box, `Option+B` branch, `Option+M` computer; `Option+P`/`Option+A` agent & model, plus **No project** and **Coordinator** toggles).
  - **Changes**: Whole-project diff (**Whole branch**, **Uncommitted only**, **Against a branch**, **One commit**), Unified/Split, **Hide test files**, **Viewed** checkboxes, line/range **Comment** (attached as a pill to the last-clicked chat), hunk/file revert, and bottom Commit / Push / PR / Merge bar (blank message uses AI). Keyboard: `J`/`K` hunks, `]`/`[` files, `C` comment, `V` viewed, `O` open in Files.
  - **Files**: Project file tree + editor tabs, Markdown/HTML/Excalidraw editing, inline Markdown annotations & HTML Agentation (sent to last-clicked chat), external-change diff, CSV/TSV tables, JSON formatter/tree, PDF/image/font previews, read-only SQLite browser, and **Search in Files** (`Cmd+Shift+F`).
  - **Browser**: Embedded Chromium (CEF web runtime, manageable in **Settings > Browser > Web runtime**) with Profiles, splits, DevTools, mobile Page Size, **Lend to Agent** (hands a signed-in tab to a coordinator/agent with **Take back**), and **Agentation** visual annotations (`Cmd+Ctrl+A` / `Alt+Shift+A`, captures element screenshots + notes for chat). **Open Externally** opens the page in your default browser; a page that runs on another computer (its `localhost`) opens there too, over Ghostex's connection to that computer: at the same address, or with another port number when that one is in use on this computer. It works while Ghostex is open and connected to that computer, only on this computer (it is never opened to the network, and a Share Link never shows it). A dev server you start on this computer later on the same number gets it back; on Linux it says that the port is in use, until you turn off **Show in the sidebar** for the other computer in **Settings > Devices** (click it). When nothing answers there, a notice under the button says it might not work, and a second click opens it anyway. **Open in External Browser** and **Open Link in Default Browser** on a link do the same everywhere (chats, Inbox, terminals, Files, Live pages): never the embedded browser instead, and that notice has **Open anyway** on a link. A Live page of another computer opens outside directly while that computer is connected.
  - **Issues** (formerly Work): Unified Linear/GitHub/Jira tickets and PRs with CI checks, reviews, team-flow checklist, linked Slack threads (in team Work workspaces), **Start chat**, **Start in cloud**, and **New ticket**.
  - **VS Code**: Embedded `code-server` (optional install, links local VS Code settings/keybindings/snippets/MCP via `codeServerLinkVscodeUserConfig`).
  - **Storybook**, **Beads**, **Automate**, **Terminal**: Static Storybook preview (with Agentation), Beads issue tree/board, scheduled runs, and a right-side command terminal independent of the bottom Commands pane.
  - **Tab actions**: Drag to reorder; right-click to **Pin tab**, **Reload**, **Sleep/Wake**, **Open externally**, **Show in** (This Project / This Space), or **Pop Out** to its own window; middle-click a tab to close it, a pinned one too.
  - **Opening outside closes it here**: a page or document you open in your browser or another app closes in Ghostex once it is open there. It stays when nothing could open it, or when you typed something that isn't sent or saved yet. To keep it open here as well, turn on **Keep the page open in Ghostex too** (`keepPageOpenWhenOpenedOutside`) under **Settings > General > Power User Flags**.
- **CLI & settings**: `ghostex open <path>`, `ghostex edit <file>`, `ghostex browser --help`, `ghostex issues start <ID> [--cloud]`. Key settings: `closeSidePanelWithLastTab`, `keepPageOpenWhenOpenedOutside`, `changesHideTestFiles`, `fileChangesOpenTarget`, `agentPreviewBrowser`, `browserFileOpenTarget`, `documentFileOpenTarget`, `otherFileOpenTarget`, `filesZoomPercent`, `keepViewsLoaded`.
- **Gotchas**:
  - Embedded Chromium plays MP4 (H.264/AAC) and WebM (VP9/AV1/Opus). HEVC (H.265) video plays only where the computer can decode it; otherwise a Play button opens it in the system player, as do links to `.mov`, `.avi`, `.mkv` and similar files. Uninstalling the CEF web runtime hides Browser, VS Code, Issues, Canvas, and web views.
  - Only the active view plus 2 recent tabs stay loaded unless `keepViewsLoaded` is on.
  - **Keep on Top** is unsupported on Linux Wayland; mobile **Changes** is read-only; Issues view is desktop-only.

---

## Sidebar

### The rail (the column of icons at the window's left)

Always-visible narrow icon column at the left edge for app-wide tools, hubs, bots, saved links, Docs, Usage, and Settings (even while the sidebar is hidden).

- **Open / enable**: Always on. Default 5 icons (with Ghostex Flow on also **Flow**, with **Classic** in `⋯`, and in the Flow window **All panes**, right under Flow): **Toggle sidebar**, **Search**, expand **arrow**, and at the foot the **account usage switch** and **Settings**, plus **Hey Ghostex** (a microphone that turns it on or off) once it is set up. Click the arrow (**Show X more**) to reveal tucked icons (Hey Ghostex before its setup, GBots, Remote screen, Hermes bots, Autopilot, Claude, Grok Bot, Codex Web, Hermes Web, Freefall, Storage, Media Gen, Docs, and Usage) plus `⋯` (**Live pages**, **Library**, **Agents Hub**, Theme Floating Editor, Commands, Devices, Extensions, Dev servers, Resources, Storage installer, custom **Links**). Right-click icons to **Keep in rail**, **Tuck away**, or **Unpin**; drag them to reorder.
- **What a new user starts with**: Someone whose first Ghostex has this rail starts with **All panes** (in Flow), **Search** and **Devices** on it; **Flow**, Media Gen, Docs, Usage and **Hey Ghostex** (until it is set up) behind the arrow; and Voice Call, Agents Hub, Theme, Commands, Storage, Dev servers and Resources in `⋯`, in that order. **Classic**, **Remote screen** and **Autopilot** start turned off: turn them on in **Settings > Extensions > Panels & menus**, under **Off on the rail**. Bots and web agents (GBots, Claude and the like) show behind the arrow once their switch is on. Whoever used Ghostex before keeps the rail they had, and **Reset all settings** brings back the one you started with.
- **Keep the tucked icons open**: The arrow becomes a pin once they are open: click it again to keep them open (also after a restart), and once more to fold them. Unpinned, they fold after a pick or 8 seconds after the pointer leaves the rail.
- **Turn things off from `⋯`**: Point at a row and click its **x** (right of the pin), then click the red **x** again. The menu stays open for the next one. What has a switch in **Settings > Extensions** is turned off there too (GBots, Voice Call, Claude, Dev servers, installed extensions); what has none (Theme, Commands, Agents Hub, Docs) is only hidden from the rail and `⋯`. Nothing is deleted, except that a link of your own is removed. **Undo** shows for 5 seconds. **Extensions** at the end of `⋯` opens **Settings > Extensions > Panels & menus**, where everything turned off this way has a switch under **Off on the rail**. An icon on the rail must be unpinned first to show in `⋯`. With the keyboard: Delete, then Enter. Only the user can do this; there is no command for it.
- **CLI & settings**: `sidebarRailKept`, `sidebarRailPins`, `sidebarRailOff` (per computer, not synced).
- **Gotchas**: A red dot on the expand arrow means a tucked icon needs attention. On macOS (non-fullscreen), traffic lights occupy the top row. Side-panel views and the Notifications bell never go on the rail. The account usage switch and Settings are always there and can't be unpinned, tucked away or moved; with no account to show, the switch opens **Settings > Accounts**.

### The Inbox of every project

Cross-project, cross-computer queue of everything waiting for you: approvals, questions, Needs you to-dos, Live pages, and finished work.

- **Open / enable**: Always on. Click **Inbox** under **New session** in the sidebar (phone: the bar above the bottom buttons says what waits now, such as "2 blocked, 20 pings": tap it for Catch up, tap its **+83** for the whole Inbox, swipe it down to hide it; or `☰ > Inbox`). Click the play icon or **Catch up** for focused one-by-one triage (`1–9` answers, `1` also approves a page for review, `←` Later, `S` Snooze, `R` Reply, `O` Open link, `→` Seen or Next, `Z` Undo, `F` Full page, `Esc` Stop). In the full Inbox the row at the top says what is open beside the list (its project, kind and age) and has **Skip**, `⋯`, **Full page** and **Stop**; a Live page fills everything between that row and the row of buttons under it, and the page's own **Ask for changes** and **Send** stand at the right end of that row (they float over the page when the window is too narrow for them); a page for review has **Approve** or **Merge** there. **Full page** (`F` or the **⤢** button) gives the Live page the whole window, without the list, the sidebar and the rows, and stays on for the pages that follow; move the mouse to the top edge to bring the top row back, and press `F` or `Esc` to leave (in the browser version that row stays, and its **⤢** leaves). While a page has the whole window, `1` approves one for review and `→` goes on; their buttons are back when you leave Full page. The buttons under an item are the same five on every item and never move: Later, Snooze, Reply, Open or Dismiss, and last Seen or Next; what a card doesn't have is dimmed. The last button and `→` never approve or answer, so you can press them quickly: on a question, an approval, a suggestion or a page for review they say **Next** and leave it in your Inbox. On a card, **Approve** (**Merge** on work that waits to be merged) and the answers are numbered above the buttons. A chat's own Catch up (the play button on the Inbox above its chat box) opens over the app; the size button beside its **×**, or a double click on its top edge, makes it fill the window and centers it again, and the next one opens the way you left it.
- **Key capabilities**: Pink badge counts actionable pings only (not finished work). Every item is one line: its title and, at the right, how long ago it came. Only one that waits for your yes has a mark before the time: **Merge?** (finished work that goes in when you say so), **Allow?** or **Secret**; the ones to merge stand first in Review. Everything without a mark can wait. Point at it, or reach it with Tab, and its buttons take that place; a heading's buttons (the clock, play, the `⋯`) show the same way. Its `⋯` menu (also a right-click, or a long press on the phone) starts with **Go to** and the name of the chat that sent it: that opens the chat where the item was sent, marked for a moment. The name after **From** on its card does the same (`Alt`/`Option`: beside this chat), and `C` on the selected row. A closed or sleeping worker opens to be read and isn't started; one on another computer opens there. **Back to Inbox item** over the chat box returns. Ghostex's own items name no sender. A click opens its card with all of it. In a chat every kind opens as the same card over the chat: `1–4` give its answers, `R` replies, and `Esc` or **×** closes it without answering, so it stays in the Inbox. In the full Inbox a request for permission has **Allow** and **Deny** on its line, and **Always allow** in its `⋯`. A red shield, and a red dot beside the chat, is an agent that asks for your permission; pink is a question. Urgent approvals and secret requests sit on top, then each project's pings, reviews, and finished work (**N finished** has its own play button Catch up, and two check marks that clear them all), with Suggestions last (**Dismiss all** is in its `⋯`). Each suggestion has a rating right before its time, each in a light color of its own, and the list is sorted by it: **P0**, highest: broken or unsafe right now; **P1**, high: hurts many people or comes up every day; **P2**, medium: good, can wait; **P3**, low: nice to have. Pointing at it shows those words; on the phone, holding the row does. The agent gives it; **Rating** in the row's `⋯` changes it, and your choice stays. Suggestions without one are rated by the Background model in one go. While Catch up is open, new items join at the top of their section marked **New** and come after the last one; the item on screen stays. The next two Live pages load ahead of time while the Inbox is open, so they open at once; they stay silent and still, and don't count as seen, until you get to them. A notice at the bottom of the list names what you did last, and its **Undo** goes back step by step as long as Catch up is open (answers and approvals only until they are sent, see **Unsend**). Without the list it stands at the bottom left, or in the top row with a Live page and in a low window. A click on a done item in the list beside the card opens it to look at and it stays done; the **Restore** arrow on the row under the mouse, also in its right-click menu and on the opened item, makes it unread again on every device. What was approved can only be looked at, and so can an answer without a page. On an answered Live page the arrow is **Take back answer**: the page is open again with your picks, notes and pictures still filled in, and the agent isn't told. Change something and send it again: the same agent gets the new answer with what changed. **Put answer back** undoes it. A page has the same menu as a row (Recent, Inbox, Catch up, right-click) as when it is open. Approvals, secret requests, sign-ins and pairing are one row each that says what is asked (**Run: git push**); click it for a floating card with every answer (`1`, `2`, `3`), and `Esc` closes the card and leaves the row. Outside Catch up, supports inline **Done**, **Choices**, **Seen** (8s **Undo**), **Snooze**, **Dismiss**, bulk `⋯` actions (**Mark all pings as read**, **Dismiss all pings**, **Approve all in Review**, **Clear all finished**, **Remove all answers not sent**, each with 8s **Undo** except Mark all as read; permissions and secrets stay), **Mute project** (the same mute as in the sidebar), and **All projects** filtering. The row above the list has the counts and these for the whole Inbox; the button beside its `⋯` is **Collapse All**, and with everything folded **Expand Previous**, which opens what was open before (on the phone both are in the `⋯`). The Inbox above a coordinator's chat box has the same button (phone: hold the **Inbox** bar). The clock on **Urgent** and on each project is **Snooze all** (also in the `⋯`): it puts everything under that heading off for 1 hour, 1 day, until you bring it back, or a time you pick, with **Undo**. Its dots go away in the sidebar, on the app icon and on the phone until then. Nothing is answered: an agent that asked for permission or a secret stays paused, and what arrives later shows as usual. If a chat is deleted before it took your answer, the answer stays in the Inbox as one row, **Not sent: your words**, with **Copy answer** and **Remove** (8s **Undo**) in its `⋯` or right-click menu (hold the row on the phone). Closing a chat keeps its waiting messages; when you reopen it they are back but paused, and nothing is sent until you press **Send now** or resume them.
- **CLI & settings**: `ghostex notifications clear [--before today|30d]`, `ghostex open-page inbox`.
- **Gotchas**: Coordinator worker items roll up into their coordinator's Inbox rather than listing separately. On mobile, swiping left skips locally without dismissing; `✕` dismisses everywhere except approvals.

### Getting started (the card at the sidebar's bottom)

Six steps that show how Ghostex works best: start a coordinator, ask it for a Live page, open it from your Inbox, reply on it, ask for changes, and get your first review. Three more follow under **Going further**: 10 worker threads (counted in total), a cloud machine (costs money at the provider you choose) and two agent makers in one project. Each earns a badge.

- **Open / enable**: At the bottom of the sidebar. A click on a step opens where you do it. The arrow folds the card to one line with the percent; with the sidebar hidden, the percent is a ring at the bottom of the rail. The `✕` removes the steps after asking.
- **Key capabilities**: The last row has **Connect phone** (until a phone is paired) and **Feedback or Bug**. It stays when the steps are done or removed, and has its own `✕` then; both are also in the `☰` menu.
  - **How Ghostex Works** (`☰ > Ghostex > How Ghostex Works`, or Quick Access) opens after the first setup and shows one task with a coordinator from start to finish. The first setup has no Skip; quitting brings it back at the same screen.
  - Setup, at the first start, turns on only the agents you pick; turn on more in **Settings > Agents**. It doesn't ask for the phone: use **Connect phone** on this card.
- **Gotchas**: Steps you did before the card existed are ticked already. Each computer counts its own. The phone app has no such card, but shows the badges.

### Achievements (badges)

Twenty badges for using Ghostex well, from the first coordinator to a phone and a second opinion on the work. The Getting started steps are the first ones (a cloud machine is not needed for the twenty). With all twenty come a picture to share, **Post on X**, and twelve extras for fun.

- **Open / enable**: Always there. **Achievements** in the rail's `⋯` menu under General (pin it from there), Cmd+K, or `ghostex open-page achievements`. On the phone: **More > Achievements** in the `☰` menu.
- **Key capabilities**: A click on a badge says how to earn it, how far you are, and for some takes you there. A new badge shows for a few seconds at the bottom of the sidebar, one at a time and minutes apart. While the offer is on, the page also has a free short call with the maker of Ghostex for the full set.
- **Gotchas**: The nine steps count what you did before; the other badges start at zero. Badges stay on your computers; with settings sync on, one earned on one computer counts on the others too. No badge has a deadline or goes away.

### Project and Unified sidebars

Manages projects, workspaces, Spaces, connected computers, session groups, and session states (Drafts, Pinned, Working, Parked, Snoozed).

- **Open / enable**: Toggle sidebar with `Cmd+B`. Switch between **Project** (default) and **Unified** in **Settings > Sidebar** (`sidebarView`) or `☰ > Sort & Filter`.
  - **Off by default**: **Spaces** (`sidebarSpacesEnabled`, **Settings > Sidebar**), **Workspaces** (`workspacesHidden`, **Settings > Extensions**), **Delayed Send** & **Close After Done** (`delayedSendEnabled`, `closeAfterDoneEnabled`, **Settings > Extensions > Staff picks**), **Session Tags** (`sessionTagsEnabled`, **Settings > Extensions > Staff picks**).
- **Key capabilities**:
  - **One list for every computer** (`sidebarSeparateByMachine`, default One list): Merges projects across connected computers into one list (click computer icons on a project header to filter per machine; **More > Clone on…** clones a repo to another computer). Switch to **A tab each** for separate computer tabs.
  - **Projects, icons & extra folders**: The arrow at the end of **New session** opens Terminal, Coordinator, Browser, and **AI Adds a Project** (also **Ask an agent** in Add Project—finds/clones the repo you describe via `ghostex projects find|open`; its chat is called **New project** or **Add project: <name>** until it gets a title or you rename it). Column-based **Add Project** picker covers local folders, git repos, remote browsing, and cloning; **Edit Project** changes name and icon (auto-detected logo, letter, 59 icons, or picture + color via `ghostex project-icon`); **Folders > Add Folder…** passes extra folders to Claude/Codex (`--add-dir`) and Gemini (`--include-directories`); **Close Project** parks it in Recent Projects without deleting chats; safe disk move via `ghostex move-project-folder`.
  - **Spaces vs. Workspaces**: **Spaces** (`Ctrl+1–9` Mac, `Ctrl+Alt+1–9` Win/Linux) are visual sidebar groups of projects (with **Home** and **Active projects**). When the row has no room for all of them, it keeps the ones used last, and the three dots at its end list them all: type to find one, Enter opens the first, drag one up or down to put them in the user's own order. The phone's list does the same from seven Spaces on. **Workspaces** (`Ctrl+Option+1–9` Mac, `Alt+Shift+1–9` Win/Linux) isolate projects, Spaces, Connectors, Linear/Jira keys, primary issue tracker, Claude and Codex accounts, team backend, and Browser cookies (e.g., Personal vs. Work). Pick a workspace's accounts in **Settings > Workspaces**: its new chats and threads start on them and automatic switches stay among them, an account you pick for a chat still wins, and when none of them is signed in and turned on for automatic use the normal **Settings > Accounts** rule applies (one at its usage limit still counts: its chats wait or ask).
  - **Session states & dots**: Orange = working, blue = done, pink = unanswered question/form, red = highest-priority blocker (approval, crash restart, failed model change, a message that could not be sent, safety stop, or **Not moving** after 8m silent—pause with `ghostex wait --for 2h "<reason>" -- <command>`). A small blue dot on the row's icon = text of yours the agent does not have yet: an unsent draft, or a message it has not been given yet (the row's tooltip says how many). **Parked** sessions auto-sleep and auto-unpark when you send a message (auto-park after 7 idle days or PR merge). **Snoozed** hides a session temporarily.
  - **Click a project**: It folds or unfolds. When its coordinator is its only chat, the project shows the coordinator's crown after its name and the click (or `Enter`) opens the coordinator; right-click the crown for the coordinator's own menu. The arrow is dimmed and the project does not unfold, unless the coordinator has threads under it: then the arrow, or `Left` and `Right`, still shows and hides them. With a second chat or a terminal in it, it folds and unfolds like any other. Not in the Unified sidebar or on the phone.
  - **Open a session**: A click shows it in the pane you are in; `Option`-click (`Alt` on Windows and Linux) opens it in a new pane beside, and dragging its row onto a pane picks the side.
  - **Several chats at once**: `Cmd`-click (`Ctrl` on Windows and Linux) or `Shift`-click chats in the sidebar to select them. Then drag any of them to move all (in Ghostex Flow also beside a pane, or into one as tabs), or right-click one for **Pin Selected**, **Park Selected**, **Sleep Selected**, **Close Selected** and the rest. One **Undo** puts a move back for all.
  - **On the phone**: with Spaces on, the Sessions page is titled with the open Space's name and says how many chats it has. Tap the title for the other Spaces, or swipe sideways. Every chat is one line: a dot says working, done or waiting, else it shows when it was last active; hold it for its whole name, its branch and its actions. A project's `+` starts an agent, a terminal or a coordinator. **Settings > Sessions > Sessions page** switches between **One title** (default) and **Icon row**, with every Space as an icon on top.
  - **Close Inactive / Sleep Inactive** (project `⋯`): leave alone what works, waits on you, runs a background process or has a red dot, and a coordinator while any of its threads or their subworkers does.
  - **Mute** (right-click a project, or **Mute Space** on a Space; hold it on the phone): nothing from it reaches you until you **Unmute** it: no notifications, sounds or phone pushes, no dots, and it is left out of the Inbox, Notifications and every count. It stays in the list, dimmed with a crossed bell; hover it to see how many chats wait. A project on several computers is muted on all of them that are connected at that moment; mute it again for one that was away. In a muted Space a project can't be unmuted alone. Afterwards what still waits is back in the Inbox and as dots. An account that is signed out and a guest who joins a shared chat still show in Notifications. What is muted on this computer is listed in **Settings > System > Notifications > Muted**, everything in the **Inbox** under **Muted**.
  - **When sidebar is closed**: **Hide it fully** (default) or **Keep a narrow column** of project tiles (`sidebarWhenClosed`); hover the left edge to peek. Cycle visible sessions with `Ctrl+Tab` / `Cmd+Shift+]`/`[`.
- **CLI & settings**: `ghostex projects [--all]`, `ghostex projects close|reopen|find|open`, `ghostex add-project`, `ghostex rename-project`, `ghostex project-icon`, `ghostex remove-project`, `ghostex project-folder add|remove|main`, `ghostex move-project-folder`, `ghostex spaces`, `ghostex workspace`, `ghostex session-groups`, `ghostex park-session`, `ghostex delayed-send`, `ghostex close-after-done`, `ghostex wait`. Key settings: `sidebarView`, `sidebarSeparateByMachine`, `sidebarSpacesEnabled`, `workspacesHidden`, `defaultAgentId`, `newSessionAgentScope`, `sidebarWhenClosed`, `enableSessionParking`, `autoParkIdleSessions`, `autoParkWhenPullRequestMerges`, `delayedSendEnabled`, `closeAfterDoneEnabled`.
- **Gotchas**:
  - Dragging a chat onto another project in the sidebar only changes its visual grouping; use **More > Move to Project** (or `ghostex move-session-to-project`) to actually move it.
  - `move-project-folder` runs locally only, requires same drive, and refuses while sessions are running or Files has unsaved edits.
  - Per-project computer icon filters and narrow-column collapsed sidebar are desktop-only (not web).

---

## Commands pane

Dedicated command-terminal pane docked below the workspace (or on the right), separate from agent sessions and the side-panel Terminal view.

- **Open / enable**: Always on. Toggle with `Cmd+J` (Mac), `F12`, `Shift+Esc`, or the header button. Change dock side in **Settings > Terminal > Customize the terminal > Commands pane side**.
- **Key capabilities**: Auto-minimizes after 1 min idle by default (configurable in **Settings > Terminal > Customize the terminal**); lock icon (**Keep open**) pauses auto-minimize per project; middle-click closes a tab (or all tabs on empty bar space).
- **CLI & settings**: `ghostex run-in-terminal --project-id <id> -- <cmd>`, `ghostex terminal`. Settings: `commandsPanelAutoMinimize`, `commandsPanelAutoMinimizeDelaySeconds`, `commandsPanelSide`, `commandsPanelDefaultHeightPx`.
- **Gotchas**: Independent from the side-panel **Terminal** view—tabs are not shared between them.

---

## Sessions

Persistent agent and shell sessions (kept alive by `zmx` / `wmx` across app restarts) with search, forking, importing, switching, sleeping, and export.

- **Open / enable**: Core session features are always on.
  - **Search / Quick Access**: `Cmd+K` (`Ctrl+K` Win/Linux) searches chats (titles + full text, excluding workers/subworkers in UI; `ghostex sessions search` still finds them), Live pages, projects, Spaces, files, the Inbox (also what is snoozed or answered), coordinators' work items by number or title, commands, settings, and prompts (`Cmd+P` Chats, `Cmd+Shift+P` Commands, `Cmd+O` Files, `Cmd+Option+S` Prompts).
  - **Session Tags**: Off by default (**Settings > Extensions > Staff picks**, `sessionTagsEnabled`; favorites still work while off).
  - **Background model**: **Settings > Background model** (Auto / Pick model / Off) — runs auto-naming, Generate Name, commit messages, Catch Me Up, untitled board items, GBot memory reflection, and `ctx.ai.quick` with no tools/MCP attached.
  - **Import Chats**: `☰ > Import Chats...` (requires **Read chats from outside Ghostex** on in **Settings > Accounts > What Ghostex reads**).
- **Key capabilities**:
  - **Clear & Compact**: `/clear` in Native Claude/Codex defers until the next message; `ghostex clear-command` and `ghostex compact-command` act on idle sessions.
  - **Forking & Branches**: **Fork** (Claude, Codex, Pi, Empryo, Copilot, Grok Build, Muse Code, Native OpenCode & Antigravity) or **Fork from here** (any agent) splits a chat; **Branches** switches sibling forks; **Bring back to parent** sends only new fork turns back.
  - **Sleeping & Native auto-stop**: Auto Sleep (`autoSleepAgentIdleMinutes`, off by default) sleeps idle Terminal-based sessions & background views. **Native chats** have no manual Sleep—Ghostex quietly stops their process after about 2m idle (8m while the chat is open in front of you; holds up to 4h for background work) and starts it again where it left off as soon as you type or a message arrives. Nothing is lost and no draft is touched.
  - **Seamless switching**: Change **agent** mid-chat from the model picker (hands over last 20 turns + full transcript; switching back resumes the original thread), or move **project/computer** via the where-pill above the chat box.
  - **Import & Export**: Imports chats from Claude Code, Claude Desktop (local Code tab), T3 Code, and Codex across accounts. Export writes Markdown with configurable history range and section filters (never copies secrets).
  - **When a chat or terminal can't start**: A card stands where it was to open and says why, with **Try again** and **Close**; it stays until you press one, also after Ghostex restarts, and its row in the sidebar has a red dot. What you typed is kept and waits in the message box once the chat starts. An agent that isn't installed has its own notice with **Install**, and a missing project folder is marked at the project's name.
- **CLI & settings**: `ghostex sessions [--all|--json]`, `ghostex sessions search <text>`, `ghostex attach|focus|sleep|wake|kill|rename`, `ghostex clear-command`, `ghostex compact-command`, `ghostex fork-session`, `ghostex bring-back-fork`, `ghostex switch-chat-agent`, `ghostex move-session-to-project`, `ghostex import-chats`, `ghostex export-transcript`, `ghostex find` (`gx f`), `ghostex history` (`gx h`). Settings: `sessionTagsEnabled`, `sessionTitleGenerationAgent`, `backgroundModel*`, `autoSleep*`, `readChatsOutsideGhostex`.
- **Gotchas**:
  - Stopped Native chats still report `sleep` in `ghostex sessions --json` for CLI compatibility even though the UI shows them as idle.
  - **Background model** has no mobile Settings page and is per-computer unless **Settings > Sync > Agent defaults** is on; Antigravity is excluded as a background model.
  - Agent-invoked `ghostex import-chats run` stops and requires `--confirm` after user approval; excludes Claude cloud & Cowork sessions.

---

## Session Chat

Native chat interface for every supported agent: composer, prompt queue, Unsend, approvals, questions, forms, Live pages, Boosts, dictation, wake word, Read aloud, side chats, compaction, accounts/limits, and transcript views.

- **Open / enable**: Default for supported agents; toggle Chat/Terminal with `Option+G` (`Alt+G` Win/Linux). Settings split across **Settings > Chat**, **Chat Box**, **Chat Transcript**, **Boosts**, **Dictation**, and **Accounts**.
  - **Off by default**: **Read aloud** (`readAloudHidden`), **Chat Status Line** (`chatStatusLine*`), **Tool call lines** (`chatToolCallLines`), **Catch Me Up** (`chatCatchMeUp`), **Session notes** (`sessionNotesHidden`), **CLIProxyAPI hubs** (`cliProxyApiEnabled`), **Hey Ghostex** (**Settings > Dictation**, user-only, requires Hex), **Queue while working** (**Settings > Chat > Power User Flags**).
  - **On by default (beta)**: **Quick Compact** (**Settings > Extensions**, `backgroundCompactionEnabled`).
- **Key capabilities**:
  - **Composer, Unsend & Queue**: Optimistic send with **Unsend**, a 5s wait (off for new users, on for whoever used Ghostex before 15.0.0; they are asked once, after a message, on a card at the bottom of the sidebar whether to keep it) (`Esc`/`Ctrl+Z` cancels, `Cmd/Ctrl+Enter` sends immediately). Answers, replies and approvals from the Inbox, Catch up, Live pages and the capture box wait the same time (**Settings > Chat > Unsend**, 1 to 60 seconds) under a notice with **Undo**, on the computer and the phone; Undo brings the card, the words, the picks and the page back. With Unsend off a message goes at once, and those answers still have 5 seconds of Undo (the capture box none); prompt queue (`Tab` to queue, Pause/Resume/Send now); `Ctrl+Enter` Interrupt & Send; `Option/Alt+Enter` Compact & Send; right-click Send for all the ways to send (arrow keys and `Enter` pick one); `Esc` twice to interrupt (+ 10s **Force stop**); Stash Prompt (`Option/Alt+S`); Maximize Chat Box (`Option+Ctrl+M`); a taller empty chat box, 1 to 6 lines (**Settings > Chat Box > Lines in the chat box**, on the phone its own in **Settings > Chat**); **Tab indents** (**Settings > Chat Box > Power User Flags**, off by default): `Tab` indents instead of queueing, `Shift+Tab` takes the indent away and leaves the chat box when there is none; auto-saved & recovered drafts (`Saved Prompts > Recovered`); paste images up to 32 MiB with **Mark up**; `!` shell prefix (Claude/Codex/OpenCode). On the phone, the chat box's `•••` starts with two rows of tiles: Rename, Files & Links, Side Chat, Attach, then Files, Changes, New Terminal and **Find** (searches the chat).
  - **An agent that doesn't start**: a message sent to a new chat waits for its agent. After 15 seconds the card **Claude is slow to start** offers **Retry**; Ghostex stops waiting for Claude after 2 minutes (**Claude didn't answer**). An agent that closes with an error shows **Claude stopped right away**, with its words behind **Details**. **Try again** starts it again, and in a chat without replies **Use another agent** goes on with another installed agent. The message stays in the chat and goes out once, when an agent runs.
  - **Mentions, IDs & Side chats**: `/` commands & skills, `@` files/models, `#` messages/PRs, `+` other agent sessions, `*` Boosts. User messages get permanent IDs (`M1`, `M2`…) browsable in **History** and referenceable with auto-quoting (`ghostex message show M12`, `ghostex question show Q12`). `/btw` or `/side` opens a parallel **Side chat** without interrupting the main agent (**Bring back** merges its summary).
  - **Find a Live page**: `Cmd+K` finds pages by the words on them, your answers and notes, and their videos (type "video"), each with a small picture; the kind **Pages** lists them all. **Live pages** in the rail's **⋯** menu (pin it there to keep it on the rail; also `ghostex open-page live-pages`; on the phone **☰ > Live pages**) shows every page by day, with the same search and filters for project, answered or not, starred or not, and with a video. Replaced and withdrawn pages are not found. A computer with an older Ghostex has its pages found by title only.
  - **Visuals, Forms, Live pages & Boosts**: Agents render **Ghostex visuals** (charts/tables/stats), **Ghostex forms** (structured question cards), and **Live pages** (sandboxed frosted-glass HTML popups with per-card partial submit on 5+ questions, standalone HTML export with its videos inside + answer import, and **Send to Claude** under `⋯ > More`: a new chat in which the user's own Claude Code puts a copy on claude.ai as a private artifact; the user presses Share there. It needs a paid Claude plan and Claude Code signed in with /login, answers come back only as Export answers text, and Ghostex starts it only on the user's own press). The sections of a Live page and the headings under them have numbers (1, 1.1, 2.4), so you can write "make 2.4 smaller" in the chat or in **Ask for changes**; a new version of the page keeps the numbers. On a page with two or more questions, small marks at the right edge show which are answered: hover them (or reach them with Tab) for a list of all questions with your answers so far, and click one to go there. In a narrow window and on the phone, press the count ("2 of 5 answered") for the same list. The bar of a Live page names the chat that sent it (the worker's, when a coordinator passed it on); a click opens that chat where the page was sent, and in a narrow window only the agent's logo stays. The button between Hide and the X of a Live page's own window fills the screen with it, and the next click centers it over Ghostex; a double click on the page's top edge does the same. The next page opens the way you left the last one: maximized, centered, or at the size and place you gave it by hand, whichever came last. Click a picture on a Live page to open it large and zoom in; right-click it to save or copy it. **Find in page** looks for words in the open page, also in its folded parts, tabs and tables: **More** in the page's `⋯` menu, on the computer and the phone, or `Cmd+F` / `Ctrl+F` on the computer. In the desktop app, **Export as PDF** in the `⋯` menu of a page's own window or of a page open in Catch up, under **More**, saves it as a PDF with your answers and notes, without the empty boxes and buttons. **Boosts** (`*` or Boost pill, customizable in **Settings > Boosts**) attach reusable prompt templates (*Live page*, *Chart it*, *Browser use*, *Computer use*, *Triage*, *Lead*, *Swarm*, *Heavy work on a box*, *Ship it*, plus custom Boosts). *Triage* makes one Live page per topic, most urgent first; add "on one page" to your message to get a single page.
  - **Sounds**: A sound an agent makes (Codex's sound tool, or any tool or connector that gives one back) plays right in the chat, and so does a sound file a message links (WAV, MP3, M4A, OGG, Opus, FLAC, AAC): press Play, drag the line to move, and see its length. One sound plays at a time and nothing starts by itself. Right-click it (hold it on the phone) for the same menu a file link has: open it, copy its path, or show it in its folder. **Download** at its right end saves it to Downloads. In Flow the pane shows a speaker while its chat's sound plays; click it to pause.
  - **Pictures opened large**: Click a picture in a chat, a Live page or Files to open it large. A click anywhere, `Esc` or X closes it; the mouse wheel or a pinch zooms to the pointer, up to 20 times real size; drag to move it; in a chat, a Live page or a folder in Files with more pictures, small ones at the bottom, the arrows at the sides (shown while the mouse moves), the arrow keys, and a sideways swipe or drag go to another one. In a Live page, X and `Esc` close what is shown large first (a picture, a film in full screen), then the page. On the phone, pinch to zoom, drag to move and tap beside the picture to close.
  - **Diagrams & maths**: Mermaid diagrams and formulas (`$…$`, `$$…$$`) are drawn in replies and in documents in Files. The first one loads the drawing tool (about 2.5 MB), which needs internet that once. Until then a small spinner turns in its place. Point at it to see how far it is; **Source** shows the diagram's text meanwhile. If it turns into a red **i**, point at it to see why, and click it to try again.
  - **Dictation, Hey Ghostex & Read aloud**: **Dictate** (`Option+Ctrl+Space` / `Ctrl+Alt+Space`) records locally first with **Hex 3** (free local default), Superwhisper (Linux), OpenAI, or xAI and keeps 60-day **Past recordings**. **Hey Ghostex** (desktop only, Hex) adds always-on local wake word + pointing at things on the screen (the card names no chat while the user talks or types; once the message has ended it shows the final one, which only the user changes, and then counts down. After "over" that takes `chatUnsendSeconds`, 5s default, also 5s while Unsend is off; without "over", 7 seconds without a word end the message, `heyGhostexSendAfterPause` 5, 7, 10 or off, and it goes to that chat 5 seconds later, `heyGhostexSendToPicked` 5 or off, unless you say "no", "wait" or another chat's name; "send it" sends at once, and moving the mouse over the card holds it). A small **pill** with a microphone at the screen's edge shows that it listens: a click pauses it, dragging moves it, and the **×** on it turns Hey Ghostex off (**Undo** for six seconds). Point at it and click **Start** to open the card without saying the name, also while paused: type, or click the microphone in the card to talk, and mix both in one message. The **microphone in the rail** turns it on or off with one click (lit while it listens; right-click for **Pause** and **Hey Ghostex settings**); before the first setup it is behind the rail's arrow and opens the setup. The strip above its card has the tools, each with its key: Mouse `V` (on at the start: clicks, scrolling and typing go to your apps while you talk), Arrow `A`, Line `L`, Box `R` and Area `C` (drag what the picture shows, or click a window). `V` or Escape goes back to the mouse, and what you drew stays. After you click or type in another app, its letters are only text: click a tool in the strip to draw again. All that is drawn goes on one picture, with a number for each arrow, line and box; `X` or **Next picture** keeps it and cleans the screen for another one, `Z` takes the last one back, and the × on a small picture removes it. Without an area a picture shows the whole app that was drawn on, with every window of that app that overlaps. While typing, `Tab` or a click on the screen gives the keys to the tools, and `Tab` again to the text. **Open with a shortcut** (`heyGhostexShortcutOn`; `Cmd+Ctrl+D` / `Ctrl+Alt+D`, changed right under it, `heyGhostexShortcut`) opens the same card from any app to type in, microphone off until its button is pressed: Enter sends, Shift+Enter starts a new line, Escape closes it and keeps the text; it works while listening for the name is off, and on Linux on Hyprland and X11. A project's name, even misheard, means its coordinator, and without a name it goes by what each chat works on and by earlier corrections. When two chats could be meant the card lists chats (written to in the last day first, then running) with the best guess picked: "send it", a name, a number or a click sends it, and it counts down by itself only when your words speak for that one (arrow keys and Enter after a click on the card). **Change**, "change" or "wrong one" stops the countdown and reopens the list; **Send now** or a click on the countdown skips it. "Hey Ghostex, undo" brings back a sent one. Worker targets go to their coordinator. **Read aloud** speaks final agent replies (with per-chat **Auto-read**).
  - **Model & Effort Picker, Accounts & Limits**: Unified pill (`Option+P`) selects agent, model, effort, Fast mode, and permission mode (click saves default, right-click session-only; flippable via `chatModelPickScope`). Hover a model (on the phone, tap it) and open its info icon to read what it is for and, where the agent reports it, how many tokens it can hold. **Settings > Accounts** manages multi-account Claude (`cswap`, showing each sign-in's ~1-month expiry date with a 1-week reminder; **Sign in to Claude once a year**, the card above the accounts and after a sign-in, does all accounts on all your computers: pick accounts and computers, approve each account once in the browser, and Ghostex sends the one-year sign-ins to the picked computers, also to one that is off now. claude.ai's connectors and Remote Control need a normal sign-in, so you name one computer that keeps it (or none); when it ends there, the one-year one takes over by itself. On the other computers the one-year one takes its place once the account's chats are idle, and the normal one stays locked away there for going back. The same place approves again a month before the year ends, goes back to normal sign-ins, and helps when a computer is lost. An account on a one-year sign-in shows its usage too: its own chats report the limits with every answer, and connected computers pass on what they read, with the time and the computer's name. Extra-usage money isn't included. For a single account, **One-year sign-in** under **Sign-ins** on its page can also **Paste a token** you already have, from the phone and on another computer's accounts too) and Codex (`xswap`). Top to bottom: **Needs you** (every account that needs a sign-in, with **Pause** to put one away), each agent's accounts with their 5h and 7d usage (paused ones last, with **Resume**), **Which account gets used** (**New chats start on** and **When one hits its limit** for each agent, **More rules** for the rest) and **More** (what Ghostex reads, Claude Swap and Codex Swap, hubs). A click on an account opens its page: its usage, when Ghostex uses it and its sign-ins. Also usage-only tracking for Antigravity/Grok Build/Cursor/Copilot (on a connected computer, also one without a screen, only Antigravity can be added: pick the computer in the title of **Settings > Accounts**, then **Add account > Antigravity**; Google's page opens on the computer you sit at and you paste its code back. The Antigravity CLI has to be installed there, and **Switch Google account** is only on the computer itself), account policies (`Automatically`, `Manual (flexible)`, `Manual (rigid)`, `Paused`), automatic account switching / limit-reset credit redemption / transient error retries (collapsed to one line per error), and optional **CLIProxyAPI** hubs (`ghostex accounts hub setup`). **What Ghostex reads**, under **More** there, controls **Claude and Codex sign-ins** (`agentSignIns`) and **Read chats from outside Ghostex** (both user-only).
  - **Compaction, Transcript views & Session details**: Live `/compact` progress, **Offer to compact before sending** (`compactBeforeSendingAbove`), **Quick Compact** (background precompute on Native Claude/Codex), and **Idle compaction**. View modes (synced per chat): **Normal**, **Detailed**, **Summary** (`Option+Ctrl+S`), and **Quiet View** (default). **Marked handovers** formats structured status sections (default Coordinators only). **Session details** (context ring) shows context breakdown, files/links (`Option+Ctrl+L`), connectors, skills, memory files, tasks, and limits. **Tell agents about Ghostex** (`agentGhostexNote`, on by default) points agents to `ghostex agent-guide`.
- **CLI & settings**: `ghostex read-session-chat <sel> [--all|--grep|--format text]`, `ghostex send-session-chat-message`, `ghostex select-session-chat-model`, `ghostex side-chat`, `ghostex show <file.html>`, `ghostex page retire|card`, `ghostex visual check|build|boosts`, `ghostex needs-you add|list|done|drop`, `ghostex message show|list`, `ghostex question show`, `ghostex accounts [status|use-reset|hub]`, `ghostex agents switch-account`, `ghostex read-session-details`, `ghostex read-session-files-links`. Key settings: `chatEnterSends`, `chatUnsend`, `chatModelPickScope`, `sessionChatTheme`, `sessionChatDetailedView`, `chatQuietViewCoordinators`, `chatQuietViewChats`, `chatToolCallLines`, `markedHandovers`, `agentGhostexNote`, `backgroundCompactionEnabled`, `agentSignIns`.
- **Gotchas**:
  - Never sign the same Claude/Codex account into both a CLIProxyAPI hub and `cswap`/`xswap` (causes `invalid_grant`). Antigravity allows only one Google account per computer.
  - **Read aloud** works on macOS, web, and mobile (no Windows/Linux desktop voice yet). **Hey Ghostex** is desktop-only and skips Bluetooth headsets by default.
  - Security-sensitive toggles (`heyGhostexEnabled`, `trustProjectFoldersAutomatically`, `chatStatusLineCommandEnabled`, `agentSignIns`) are owner-only in Settings and cannot be enabled by agents.
  - Never spend a limit reset (`ghostex accounts use-reset`) without explicit user instruction. A `scope`-labeled Claude reset like `Fable` (`clears: ["seven_day_overage_included"]`) only clears Fable's weekly bucket — it does not reset regular weekly (`7d`) usage for Opus or Sonnet. Before running `use-reset` on a scoped reset (even when the user asks), check that bucket's current usage first (`ghostex accounts status` / `--json`); if Fable is at 0% (or only regular weekly `7d` is full), do not spend it silently — tell the user plainly that it only clears Fable (currently 0%) and won't give Opus or Sonnet any room, so using it would waste the reset.

---

## Terminal

Embedded Ghostty terminal surfaces with independent config, Kitty inline images, prompt editor integration, dev-server detection, and Windows PowerShell/WSL backends.

- **Open / enable**: Always built-in. Config lives at `~/.config/ghostex/ghostty/config.ghostty` (`%APPDATA%\Ghostex\ghostty\config.ghostty` on Windows). **Import from Ghostty** copies fonts/spacing/cursor only (never colors).
- **Key capabilities**:
  - **Windows environment** (**Settings > Terminal**): Native PowerShell (default; PowerShell 7 if installed, else 5.1) or WSL (requires restart).
  - **Editing & links**: `Cmd+Click` / `Ctrl+Click` opens links (non-web protocols prompt first); `Cmd+V` / `Ctrl+Shift+V` pastes text or clipboard images as links; `Ctrl+G` / `Ctrl+Shift+G` opens Prompt Editor; auto-detects localhost dev servers into **Dev servers**.
  - **Theming & font**: Independent Light/Dark/System override and palettes (default Everforest Light / Nord; a dark palette used in the light look keeps its own dark background, and a light one its light background in the dark look), background mode/opacity/image, and one **Monospace font** (default JetBrains Mono) shared across terminals, code, diffs, and chat. The font, its size and the cursor are at the top of **Settings > Terminal**; everything else is in **Customize the terminal** at the bottom of that page. Changing the size there turns on **Scale areas separately** and leaves the other areas as they are.
- **CLI & settings**: `ghostex send-text`, `ghostex read-text`, `ghostex wait-for-text`, `ghostex ports`. Settings: `windowsTerminalBackend`, `windowsWslDistribution`, `terminalFontFamily`, `terminalFontSize`, `terminalGhosttyTheme`, `terminalColorScheme`, `terminalGhosttyLightTheme`, `terminalBackgroundMode`, `terminalBackgroundOpacity`, `terminalScrollbackLimitMb`, `terminalCopyOnSelect`, `terminalDevServerDetectionEnabled`, `terminalViewWidthMode`.
- **Gotchas**:
  - Windows sessions always run with standard user rights (Codex refuses admin); use Windows `sudo` for elevation.
  - On macOS and Windows the first `Ctrl+G` loads the Prompt Editor (about 1 MB) and opens it when it is there; it needs internet that once. A small spinner at the bottom of the window shows that it loads. If an agent opens the editor itself, the terminal says it is loading. If it can't load, your computer's own editor opens instead and a red **i** says why.
  - Kitty graphics don't render in web terminals and don't survive session reattach.
  - In Codex 0.157+ fullscreen TUI, use `Shift+drag` for normal terminal text selection.

---

## Agents, actions, and orchestration

Configures built-in, custom, and ACP agents, Native vs. Terminal-based mode, CLI updates/hooks, saved Actions, Agents Hub & Agent Sync, subworkers, and cross-agent CLI messaging.

- **Open / enable**: **Settings > Agents** (`Option+A` picks agent in a new chat). Built-in agents show only when their CLI is on this computer; the others are under **Add an agent**, where turning one on offers to install it, and **Your own agent** there adds a command of your own. Each agent has one row with its model, **What it may do** (grey: the same as every agent, from **Settings > Agent Permissions**), **Update** when a newer version is out, and its switch. The arrow at the end of the row opens the agent's own page: long chats, memory, skills, its program, and under **Power User Flags** its name and command. An agent you use that doesn't work (not installed, a failed update, its resume hook off) is at the top under **Needs you** with the button that fixes it. **New chats start with** at the top is the default agent. On the phone: **Settings > Agents** > an agent > **Model**, for the computer picked at the top (needs Ghostex 14.3.0 or newer on that computer).
  - **Actions**: Off by default (**Settings > Extensions > Built-in** or `ghostex features on Actions`, `actionsHidden`).
  - **Lean Codex workers**: Off by default (**Settings > Agents > Power User Flags**, `leanCodexWorkers`).
  - **Claude in Chrome**: On by default for Claude chats (`claudeInChrome`; user-only to turn back on).
- **Key capabilities**:
  - **Supported agents**: Claude Code, Codex, Grok Build, OpenCode (v2 only), Pi, OMP, Antigravity, Hermes, Kiro CLI, Muse Code, fx, ZCode, Freebuff, DeepSeek Harness, Empryo, Neon Hub, plus Custom agents and **Any ACP agent** (`ghostex acp-agents add`). (Cursor CLI and Gemini CLI are retired.)
  - **Hermes's model**: New Hermes chats start on the model in Hermes's own settings (`model.default` in its `config.yaml`), unless a default is set for it in Ghostex (`agentDefaultModels`). Switching the model in one chat changes that chat only.
  - **Neon Hub**: OpenCode on Neon's AI Gateway (neon.com), with its own default model (Kimi K3); off by default (**Settings > Agents > Add an agent**). First set the gateway up in OpenCode 2 (https://neon.com/guides/opencode-neon-ai-gateway): the token goes in OpenCode's settings, the address in `opencode service set env NEON_AI_GATEWAY_BASE_URL <address>`. Variables set that way reach every Native OpenCode chat. Not the same as Gemini 4 Neon, Antigravity's model.
  - **Native vs. Terminal-based (`agentSessionMode`)**: Native is default for new installs on supported agents (needs no resume hooks, supports in-chat permission modes and Rewind on Claude/Codex). Switch via `•••` menu (on the computer, only when **Settings > General > How often do you use agents in the terminal?** is **Daily**; not on the phone). Native Claude checks ask rules and blocks catastrophic `rm -rf`; Native Codex enforces `.codex/config.toml` sandboxes and Ghostex secret folders.
  - **CLI install/update & hooks**: Uses official installers (or `mise` if already mise-managed). Claude, Codex, and OpenCode need no hooks (native files read directly); other agents use `ghostex agent-hooks`.
  - **Actions**: Per-project and Global saved terminal commands or browser URLs (Start button + hotkeys Start Action 1–5). In Ghostex Flow, starting one again ends its last run and starts over in the same pane. In Classic it uses the Action's own terminal when that waits at its prompt, else a new one.
  - **Run in terminal and Paste in terminal** (hover a command in a reply): The command goes to an open terminal that waits at its prompt, or to a new one. It gets a clean line: text half typed there stays above it to read. Nothing is typed into a running program.
  - **Agents Hub & Agent Sync**: Unified view of instructions (`AGENTS.md`, `CLAUDE.md`, `~/.agents/main.md`), skills (`skills.sh`, GitHub), hooks, subagents, and MCP/Connectors. On the desktop it opens on one page with all of it; the icons at its left switch between the parts (hover one for its name: instruction files, this project's skills, all skills, one icon per agent for its built-in skills, subagents and commands, hooks, settings files, sharing), each with its list and what you picked in it side by side. The search finds things in every part; Up and Down walk the icons or the list, Enter opens, Escape goes back. Opened from the rail it keeps the sidebar shown. **Needs attention** shows a card when an agent used in that project in the last 30 days stops before the end of its rules file (Codex reads 32 KB of a project's rules files in all, Antigravity 24 KB of each file). It names the agent, how much it reads and the first heading it never sees, with **Ask an agent to shorten it** (a new chat with the text ready, not sent), **Open it there** and **Hide for this project**. Other agents get no card: Claude reads the main file whole, the rest have no known limit. With a project of another computer open, the desktop shows that project's cards too, with the computer's name. The phone has the card as well. **Built into your agents** lists the skills an agent, a plugin or an account brought with it; click one to read what it is for and its whole text (read only, on the phone too). **Sharing between agents** (`ghostex agent-sync`) symlinks `~/.agents` across agents safely (backs up conflicts to `~/.local/state/ghostex/agent-sync-backups/`).
  - **Cross-agent orchestration**: Sessions spawned by an agent nest as subworkers and auto-close when done (`--standalone` makes a normal session). Use `ghostex agents` to list, create, message (`--queue`, `--interrupt`, `--with-next`), wait (`wait-reply`), set standing roles (`role set`), and deep-link sessions (`[title](Global Ref)`).
- **CLI & settings**: `ghostex agents [whoami|types|create|list|send|close|reload|wait-reply|switch-account|default|show|hide|guide]`, `ghostex create-agent`, `ghostex acp-agents`, `ghostex agent-cli status|install|update`, `ghostex agent-hooks`, `ghostex agent-sync`, `ghostex run-action <id> --project-id <id> [--scope global]`, `ghostex save-command`. Settings: `defaultAgentId`, `agentSessionMode`, `agentDefaultModels`, `agentDefaultEfforts`, `agentModelsFollowNewest`, `claudeInChrome`, `nativeNeverStopApprovals`, `actionsHidden`, `leanCodexWorkers`.
- **Gotchas**:
  - Native Codex chats can share one running Codex on Linux to save memory: **Settings > Agents > Codex > Share one Codex between Native chats** (`codexSharedByNativeChats`), off by default; a chat changes over the next time it starts. While it is on (**Resources** lists it under Ghostex as **Codex for all Native chats**), a crash of that Codex stops every chat in it, and every chat comes back by itself; one that was working says its reply is not complete: send a message to go on. The same happens when it no longer answers for a minute or two. **Codex did not stop** in a chat means its last reply still runs there while other chats work: send the message again a little later. A chat in the home folder keeps a Codex of its own.
  - Native Codex `/` menu supports only `/compact`, `/btw`, `/side`, and `/mention` (other slash commands need Terminal-based mode); Native Antigravity requires CLI ≥1.5.1 and has no Rewind.
  - Custom wrapper scripts run in Native mode only for Claude-like and OMP-like agents; on remote computers custom agents fall back to the built-in agent they work like.
  - Only the user can save custom scripts/flags/icons or delete custom agents.

---

## Coordinators

A long-lived lead agent in a project that handles quick questions itself and delegates tasks to parallel worker sessions ("threads"), surfacing work items, approvals, questions, and Live pages in one Inbox and Work panel.

- **Open / enable**: Start via `Cmd+N` + **Coordinator** pill, the arrow menu at the end of **New session** > Coordinator, or project header menu > Coordinator; promote an existing session with `More > Make Coordinator` or `ghostex coordinator promote`.
  - **Coordinator v2**: Every new coordinator starts on it. A v1 coordinator you already have keeps working and can move via the **Coordinator v2 is out!** chip above its chat box or `ghostex coordinator upgrade`.
  - **Work item topics**: Off by default (**Settings > Chat > Power User Flags**, `workItemTopics`).
  - **Continue worker threads after Ghostex closes**: Off by default (**Settings > Coordinators > Playbook**).
- **Key capabilities**:
  - **Main Coordinator & threads**: One Main Coordinator (gold crown) per project, also when the project is on several computers (the one you made main last leads), receives cross-project messages. Threads nest under the coordinator in Project & Unified sidebars, support `--read-only`, worktrees (auto-trusted), and remote computers (`--computer <name|auto>`), and auto-close 2h after being marked done (`closeFinishedWorkers`). Effort caps at XHigh for coordinators (threads can use Max/Ultra).
  - **Inline approvals, Inbox & Catch up**: Worker approvals, usage limits, sign-ins, secret requests, and unanswered >1m questions surface in the coordinator's Inbox, one row each at the top, and a click opens the full card floating over the app. The **×** on a thread's card (**Dismiss** in its row's `⋯`) puts it away on every computer and phone, with its red number in the sidebar, without answering it: the thread keeps waiting, its own chat still has the card, and **Show again** on the line that stays in the chat brings it back (**Pings** with **Mark all as read** and **Dismiss all** + 8s Undo; point at **Pings** or **Review** for a clock that has **Snooze all**, also in their `⋯`; **Approve all** in the `⋯` of **Review**, **Queue all** and **Dismiss all** (each with Undo) in that of **Suggestions**, two check marks that clear **Finished**; **Suggestions** typed as Save time/Bug/Risk/Save usage/Clean up/Idea and rated P0 to P3 (`--priority`) via `ghostex needs-you suggest`, P0 on top and the newest first inside each, with **Queue it**/**Reply**/**Later**/**Dismiss** (**Queue it**, **Comment + queue** and **Dismiss** are the icons on a row you point at; **Comment + queue** opens a box for your own words, and Enter queues the suggestion and the words as one message); **Queue it** interrupts nobody: each one waits as a message of its own in the queue above that chat's chat box, with the queue's own buttons (edit, pause, **Send now**, **Take back**, which puts it back in the Inbox) and in the order you drag them to, and they go to the agent one after the other, one each time it stops; in the full Inbox a notice names the chat and has **Undo**; the project has one list of them: the same thing from several agents is one card (**Came up 3 times** opens each one's words, **Not the same** separates one, with **Undo**), what one fix would cover too is inside that card under **Belongs with it**, a dismissed one stays away (**Dismiss and say why…** in its `⋯` tells the next agent why), and one that is being worked on becomes a step of that work; **Review**, **Finished**, **In progress**, **Snoozed**, **Recent**). `Ctrl+Option+U` (`Ctrl+Alt+Shift+U` Win/Linux) opens keyboard-driven **Catch up**; `Cmd+Shift+I` focuses Inbox. A card shows everything written for the user at once; links, work numbers and agents' notes are under **For agents** in its **⋯** menu (`D` in Catch up). In the chat, an answer given on a card shows only the user's words, under a small label naming what they answered; a click on it opens that card. What was answered, seen or dismissed stays under **Recent** for a day, with who sent it on its card. Its `⋯` (also a right-click, or a long press on the phone) has **Reply to** with the name of the thread that sent it, which opens that thread again if it was closed (**Reply to this chat** when that thread can't get it any more), **Change my answer**, **Mark as unread**, **Ask again later**, **Copy** and **Copy reference**. An answer can be changed only where it had choices; what can't be done for an item isn't in its menu.
  - **A pick with a note**: To answer with both, tick the answers (**Choices** on a chat's card, the boxes in the full Inbox), press **Reply**, write, and send: the ticks and your words arrive together, and the answered card under **Recent** shows both. In the full Inbox on a computer it works for a question with one answer too: press **Reply**, write, then press the answer. Forms and Live pages have a note box under each question. A note beside a yes that is not a plain yes itself ("not before Friday") holds back what the yes would start: After your approval work, using a limit reset, or saving a standing rule. The agent gets the pick and the note.
  - **Work items (`W<n>`) & Work panel**: Open it with **Work** in the chat's `⋯` menu (turn that row off with **Customize** there, `workTitlebarButtonHidden`). Tracks Needs you, Blocked, In progress, Waiting (`Q<n>`, `W<n>`, `release`, `ota`, `rebuild`, or `--until YYYY-MM-DD`), Later, and Finished, linking requests (`R<n>`), steps, and Live pages. Survives compaction via re-injected rules/memory/open work. A thread's Live page you answered shows in the coordinator's chat where you answered it, as `<time> Answered`, without waking the coordinator.
  - **Control panel & customization**: **Control panel** manages priority-ordered thread routing rules, toggles, and standing rules; **Customize coordinator** supports section overrides / Extra rules / Guards or a full Custom Coordinator (files in `~/.config/ghostex/coordinator/` or `<project>/.ghostex/coordinator/`).
  - **Helpers**: Stepwise v2 handoff (`coordinator handoff`), safe archive/cleanup (`ghostex cleanup`), token-budgeted screenshot inspection (`ghostex image peek`), and isolated Codex worker history (`codexShowGhostexChats`).
- **CLI & settings**: `ghostex coordinator [create|promote|status|start-thread|resolve|reopen|make-main|list|remember|set-goal|guide|upgrade|handoff|rule|panel|setup]` (alias `orchestrator`), `ghostex work item add|now|step|ask|wait|done|drop|list`, `ghostex work topic`, `ghostex role`, `ghostex cleanup`, `ghostex image peek`. Settings: `closeFinishedWorkers`, `workItemTopics`, `workerNotifications`, `codexShowGhostexChats`, `leanCodexWorkers`.
- **Gotchas**:
  - Claude (cloud) cannot run a coordinator; v1 coordinators no longer get playbook updates (upgrade to v2).
  - `--read-only` on Claude uses Plan mode (blocks file edits, not allowed shell commands); Codex uses a true read-only sandbox.
  - Phone cannot edit playbook overrides; remote threads nest on phone only when both computers run Ghostex ≥11.3.0.

---

## Docs (the Ghostex docs in a window)

Offline-capable built-in viewer and search for `ghostex.dev/docs`, with one-key handoff to Ask Ghostex AI.

- **Open / enable**: Always available. Click **Docs** (book icon) on the left rail (or behind the rail arrow / `⋯` menu). Phone: `☰ > More > Ghostex docs` (opens browser).
- **Key capabilities**: Three-pane viewer sharing the Settings window slot; live search with Enter on **Ask Ghostex AI** to open Ghostex AI beside Docs; works offline after first download and auto-checks for doc updates.
- **CLI & settings**: `ghostex docs [list|search <words>|read <page>[#section]|open [<page>[#section]]|export]`.
- **Gotchas**: Needs internet for initial download. Web build and mobile open `ghostex.dev/docs` in a browser tab instead of the native Docs window.

---

## Ghostex AI

Always-on meta-agent (formerly Main Hub / Chief of Staff) one row at the top of the sidebar that you click to talk to it, overseeing all sessions, projects, and connected computers.

- **Open / enable**: Always on in the Home Space. With several computers the row is your main computer's (**Settings > Sync**). The Ghostex AI of your other computers is in the pill above the chat box: click it and pick a computer. When one of them needs you, the row, that pill and the computer in its list show its dot: red for an approval or an error, pink for a question, blue when it has finished. Opening that chat clears it; a computer that isn't connected shows none. Right-click the row for New Chat, Change Agent and **Earlier Chats** (every past chat with it from all connected computers, closed ones too). Agents it starts are in the project they work in, or in **Chats**. Show across all Spaces in **Settings > Agents > Home folder > Show Ghostex AI on all Spaces** (Power User Flag, `chiefShowOnAllSpaces`).
- **Key capabilities**: Reads/messages any session, answers other agents' approvals/questions, routes project work to project coordinators and remote work to that computer's Ghostex AI, runs onboarding and diagnostics from logs/settings, drafts redacted GitHub bug reports (`ghostex feedback brief`), and designs custom themes (`ghostex chief design-theme`). Protects `~/.ssh`, `~/.aws`, `~/.gnupg`, keychains, and browser profiles (`homeSecretFolders`).
- **CLI & settings**: `ghostex chief status|guide|new-chat|set-agent|handoff|send|design-theme|theme-artist`. Settings: `chiefShowOnAllSpaces`, `homeSecretFolders`.
- **Gotchas**:
  - Cannot touch pairing, Easy Connect, Collab, Autopilot limits, enabling GBots, security settings, or software installs (owner-only).
  - Commands that modify Ghostex AI (`chief set-agent`, `chief handoff`) must run from an external terminal outside Ghostex.
  - Secret-folder blocking covers Codex completely and Claude's file tools only (not Claude shell commands or other agents).

---

## Project settings (Settings > Projects)

How each project is set up, and what they all share.

- **Open / enable**: **Settings > Projects** lists your projects, the one you're working in first, with their worktrees under them. Ghostex AI's home folder and **No project** (the chats listed under **Chats**) are in it only while they have a value of their own. Each row says what the project does its own way ("2 changes") or **Same as every project**. A click opens the project's page. With one project its page opens right away.
- **Key capabilities**:
  - **On a project's page**: **Run in new worktrees**, **Extra docs folder**, **Linear key** (and with Beads on, **Ticket key** and **Beads folder**), its cloud box, and what each custom view opens. A row shows the value in use and whose it is: **Only here**, **Shared** or **Its own file** (a setup file of the project such as `.cursor/worktrees.json`, once trusted).
  - **Change** opens the row: **Save for <project>** keeps it for that project, **Save for every project** shares it. **Put back** returns to the shared value; the page's **⋯** puts all changes back.
  - **Enable leads for this project**, under **Power User Flags** at the bottom of a project's page: its chats (and its worktrees' chats) may start leads without you asking in each chat. A lead works with you and starts other chats that report back to it. Off at first, because leads use far more tokens than coordinators. Only you can turn it on, in the app; an agent can't.
  - **For every project**, closed at the bottom of the list: the shared command and docs folder, and **New worktrees go in**, **New projects go in**, **Chats without a project start in**, **Files from agents go in** (see **Library and the Agents folder**) and **Folders Files looks for docs in**.
- **CLI & settings**: `ghostex settings get|set <key>`. Settings: `globalWorktreeCommand`, `globalDocsDirectory`, `globalWorktreesFolder`, `defaultProjectsFolder`, `noProjectChatsFolder`, `agentsFolder`, `manageAdditionalDocsFolders`.

---

## Chats (chats without a project)

The sidebar's list of chats, terminals and coordinators that belong to no project, Ghostex Help chats included (called **No project** before 15.0).

- **Open / enable**: In the sidebar while it holds a session; it can be folded, not hidden. Start one with **No project** above a new chat's box. Change its default folder (blank = `~`) in **Settings > Projects > For every project > Chats without a project start in** (`noProjectChatsFolder`).
- **Key capabilities**: Runs with home secret-folder protections and no Git/worktrees. Move any chat into a real project with **More > Move to Project** (or the project pill above the chat box) keeping full history and offering **Undo** (old refs keep routing).
- **CLI & settings**: `ghostex create-agent <agent> --no-project`, `ghostex create-session --no-project`, `ghostex move-session-to-project <sel> --to <project> [--if-idle]`. Setting: `noProjectChatsFolder`.
- **Gotchas**: Moving a chat does not copy files on disk, stops a working agent unless `--if-idle`, and works only on the same computer (use Move a chat to another computer for cross-machine moves).

---

## Agent Permissions (how agents ask before acting)

Per-computer permission level controlling what agents can edit or run without prompting, plus supervisor delete checks and exceptions for single projects, GBots and agents.

- **Open / enable**: Always active; configured in **Settings > Agent Permissions** (phone: **Settings > Computer > Agent Permissions**).
- **Key capabilities**:
  - **Three levels**: **Ask for everything**, **Ask for risky things** (default for new installs — auto-trusts project/worktree folders and routine edits/builds/tests, asks for risky commands), and **Skip permissions** (full auto; requires Touch ID / Windows Hello / password and pairs with **Check delete commands with the supervisor**, which blocks home/system/project wipes unconditionally).
  - **Ghostex tools & rules**: Read-only/UI Ghostex tools run freely; state-changing tools prompt (with **Always allow in this project**, manageable via `ghostex tools`). The card says what Always allow covers. For a thread started with an account, another project or another computer it covers later threads with that same account, project and computer; any other combination asks once more. An agent reads its own questions, its threads, account usage and help without a card.
  - **The page, from the top**: the level; **Fine-tune this level** (a closed row with the switches a level sets); **Exceptions** (only the projects, GBots and agents with a level of their own; **Add exception** gives a project or GBot its own, and the first choice in its menu, such as **This computer's level**, takes it off again; an agent's own mode is changed in **Settings > Agents**, which **Change in Agents** opens); **While Autopilot answers for you**; **What agents did** with the activity log; **What always asks you** with **Approve with** and a link to the full list in the docs.
- **CLI & settings**: `ghostex tools allowed`, `ghostex tools forget <n> --project-id <id> [--all]`. Settings: `agentPermissionLevel`, `agentPermissionLevelProjects`, `agentCheckDeletesWithSupervisor`, `agentApprovePlanExit`, `trustProjectFoldersAutomatically`.
- **Gotchas**:
  - Raising a computer's permission level requires physical biometric/password approval on that computer or its paired phone; agents, CLI, and other computers can only lower it, and Settings Sync never syncs permission levels.
  - Terminal-based sessions started with skip flags bypass the supervisor delete check.

---

## Autopilot (keep sessions going while you are away)

Unattended session supervisor that unblocks agents while you are away—nudging stalls, interrupting hung commands, reloading dead turns, switching exhausted accounts, answering approvals/questions within hard limits, and waking an AI supervisor for judgment calls.

- **Open / enable**: **Off by default**. Enable in **Settings > Autopilot**, the **Autopilot** pill in a coordinator chat, or `ghostex autopilot on` in an external terminal (user-only to enable or widen scope; agents can only turn off or exclude).
- **Key capabilities**:
  - **Automated recovery** (turn end + sweep every 2m): Continues interrupted tasks, kills commands hung ≥8m, reloads stuck sessions, restarts dead terminals, switches accounts on limits (or waits for reset; optional Claude limit-reset credit spend, off by default).
  - **Questions, approvals & hard limits**: Configurable per question/Live page (**Wait for me** default, **Right away**, or recommended after 5/10/15m). Approval cards obey opt-in hard limits in **Settings > Agent Permissions > While Autopilot answers for you > Steps you allow** (push branch/main, releases, PR merges, outside-project edits/deletes, public posts, allowed folders, GitHub commands). Always keeps sign-ins/2FA/payments, Codex network prompts and protected files (`.git/`, `~/.ssh`, `/etc`, configs) for the user, judged by what a step does and not by words in a drawing, post or note; asks for unreadable commands to be written more simply.
  - **Steps it holds**: A step Autopilot won't allow keeps its card for up to 30 minutes, then the agent goes on with the rest. The step stands first in the Inbox, under Urgent, from any chat, project or computer: **Allow it now** lets the agent run exactly that step, once; **Leave it out** drops it. Rows go after 7 days.
  - **Supervisor & audit**: Wakes an AI supervisor (rail plane icon) only for judgment calls and periodic check-ups (10m default). Actions show as one chat row with the reason under it and a **Turn off** menu (**This chat**, **Always**, **Configure**). Manual Stop/Esc pauses Autopilot on that session for 30m; auto-pauses offline; logs every decision for 30 days.
- **CLI & settings**: `ghostex autopilot [status|on|off|log|project|session|read-only-plan|limit-resets|checkup|flagged-removals|allowed-folders|gh-commands]`. Settings: **Settings > Autopilot**, **Settings > Agent Permissions**.
- **Gotchas**:
  - Agents can never turn Autopilot on, broaden its scope, or relax hard limits.
  - Non-Native Antigravity approvals and truncated terminal commands always wait for the user.

---

## Beads view (was Kanban)

Project issue tracker backed by the repository's `.beads` workspace and the `bd` CLI, with a draggable Kanban Board, Epic Tree, `bd dolt` sync, and one-click agent/coordinator dispatch.

- **Open / enable**: **Off by default** on new installs. Enable in **Settings > Extensions > Views** (or `ghostex features on Beads`, `kanbanViewTabHidden`). Hotkey: `switchKanbanView`. Phone: **Beads** in session long-press / terminal `⋯` menu, or under **More** in the chat box's `•••` (when enabled on the computer).
- **Key capabilities**: **Board** (Backlog, Todo, In Progress, Test, Review, Done, plus custom columns) and **Tree** (epics + **Needs a decision** for `human`-flagged items); filters, priority/dependencies/labels/comments/links; **Send to coordinator** or **Start new session** (auto-links session and moves card to In Progress); `Open in New Window` pop-out.
- **CLI & settings**: `ghostex board guide`, `ghostex board start-work <bead-id> [--coordinator] [--project-id <id>]`, `ghostex board associate <bead-id>`, `ghostex bd <args>`. Settings: `kanbanViewTabHidden`, `beadsViewLayout`, `beadsCardStatusColors`, `globalBeadsDisplayKey`, `globalBeadsDirectory`.
- **Gotchas**:
  - Ghostex does not bundle `bd` (install via the view's **Install Beads** button).
  - Phone shows Tree view only (no Kanban columns); Beads supports URL/spec links only, no file attachments.

---

## Automations

Scheduled (timer, once, interval, daily, weekly, cron with timezone) and event-triggered agent runs, plus self-scheduled agent reminders.

- **Open / enable**:
  - **Automate view** (per-project): on for new installs (switch: **Settings > Extensions > Views** or `ghostex features on Automate`, `automateViewTabHidden`).
  - Phone: `Menu > More > Automations`.
- **Key capabilities**: Event triggers fire on turn end, needs input, linked PR changes, or manual CI/script calls (`ghostex automation-fire`). Runs in local checkout, fresh worktree (with optional setup script), or an existing Thread, reporting to Ghostex AI, a coordinator, or a chosen chat. Agents schedule self-reminders (`ghostex reminder add`) that wake sleeping or closed sessions.
- **CLI & settings**: `ghostex automations --help`, `ghostex automation-save|state|run-now|fire|set-enabled|archive-run|mark-run-read`, `ghostex reminder add|list|cancel`. Settings: `automateViewTabHidden`.
- **Gotchas**:
  - Phone can create/toggle/run basic scheduled automations, while cron, event triggers, model/effort, Report to, setup scripts, and existing-thread targets are configured on the computer.
  - An automation never triggers itself or overlaps an already-running instance.

---

## Bots (Hermes agents)

Dedicated sidebar mode for external **Hermes CLI** profiles (`~/.hermes/profiles`), plus an optional read-only feed of Hermes cron runs. Completely separate from Ghostex's own **GBots**.

- **Open / enable**: **Off by default**. Enable in **Settings > Extensions > Views** (`botsHidden`; card appears only when `hermes` CLI is installed). **Bot automations** cron feed is also off by default (`botAutomationsHidden`). Toggle from the Hermes icon on the rail.
- **Key capabilities**: Gateway status dot per profile, `+` to start `hermes -p <profile>`, **New bot** wizard (blank or cloned without Discord/Telegram tokens), **Edit SOUL** / **Edit config** in VS Code, plus a Discord-like `#channel` read-only cron feed.
- **CLI & settings**: Settings: `botsHidden`, `botAutomationsHidden`.
- **Gotchas**:
  - Bots is for Hermes CLI profiles only—for Ghostex's built-in persistent bots on any agent CLI, see **GBots** below.
  - Edit SOUL/config are unavailable on remote computers or in the web build; Bot automations feed is desktop-only.

---

## GBots (beta, off by default)

Ghostex's own team of persistent AI bots (led by Ghostex AI) with custom personalities (`SOUL.md`), auto-saved memory, scheduled routines, departments, voice calls, remote/Cloud Box execution, and a local Bot API—running on any configured agent CLI.

- **Open / enable**: **Beta, off by default**. Enable in **Settings > Extensions > Staff picks / Beta** or `ghostex features on GBots` (`gbotsEnabled`; requires user approval). Open via the rail ghost icon (phone: Sessions top-right menu > **GBots**).
- **Key capabilities**:
  - **Main computer & Desk**: Live on one **main computer** (**Settings > Sync > Main computer**) and show across all devices. Each GBot has a face, role, `SOUL.md` (`ghostex gbots edit`), per-GBot permission level, and a live **Desk** (status, open work, routines, daily log, memory, files).
  - **Auto-memory & Routines**: `MEMORY.md` (up to 200 lines / 24 KB), shared cross-GBot preferences, and post-turn Background model reflection (redacts secrets). Natural-language routines support zero-cost pre-checks (Gmail, Calendar, web page, folder, shell; max 24/day). **Keep an eye on my day** (`day-watch`) creates a read-only **Day Watcher** when Gmail/Calendar Connectors are linked.
  - **Departments, Voice & Bot API**: Group GBots into departments with a lead; assign chats to connected computers or Cloud Boxes; call a local GBot via Voice Agent; export/import team presets (`*.gbots-preset.json`); expose local/SSH webhooks via **Bot API** (rate-limited, bearer-keyed, user-only setup).
- **CLI & settings**: `ghostex gbots --help` (`list|show|create|edit|memory|routine|day-watch|department|team|preset|computer|api`). Settings: `gbotsEnabled`, `gbotsChiefAddsOnItsOwn`.
- **Gotchas**:
  - Edit instructions via `ghostex gbots edit` or GBot Settings (direct disk edits to `SOUL.md` have no effect).
  - Claude (cloud) cannot run a GBot; Bot API supports Claude Code & Codex only (Claude Code only on Windows); Voice calling a GBot works for local GBots only.
  - Codex GBots below Full/Skip permissions cannot reach Ghostex tools due to Codex's sandbox.

---

## Grok Bot (drive your agents from xAI's Grok Bot)

Bidirectional bridge with xAI's external **Grok Bot** app so you can steer local Ghostex agents from Grok Bot desktop/mobile and receive agent blocker/ask webhooks back.

- **Open / enable**: Built-in extension (**Grok Bot Integration**), **on by default** (**Settings > Grok Bot** or **Settings > Extensions**). Follow the 4-step setup in **Settings > Grok Bot** to install Grok Bot desktop, add the Ghostex bot, and connect its webhook URL + key (`ghostex grokbot connect`).
- **Key capabilities**: Inbound commands run locally via `ghostex` CLI (`--as-user` logs in Agent Permissions); outbound `ghostex grokbot notify` sends rate-limited, coalesced notes according to `grokBotSends` (`asks`, `asksAndBlockers` default, or `everything`).
- **CLI & settings**: `ghostex grokbot [status|connect|notify|test|disconnect|brief|instructions]`. Settings: **Settings > Grok Bot**, `grokBotSends`.
- **Gotchas**:
  - Turning off Grok Bot Integration pauses outbound webhooks only—Grok Bot can still run local `ghostex` commands until you set **Execution on this computer** to **Never allow** inside Grok Bot.
  - Connect/test/disconnect cannot be run from phones or remote computers; Grok Bot desktop must stay running on an awake computer.

---

## Voice agent

Real-time spoken assistant (xAI Grok Voice or OpenAI GPT Realtime) to monitor sessions, hear replies, send/draft prompts, stop turns, answer questions/approvals, and start agents across local and connected computers.

- **Open / enable**: Built-in extension, **on by default** (**Settings > Extensions**, `voiceAgentHidden`). Add an API key (or OpenAI Codex ChatGPT sign-in) in **Settings > Voice Agent**. Start/stop via header `⋯ > Voice Call` (pinnable headset), `Option+Ctrl+V` (`Ctrl+Alt+Shift+V` Win/Linux), or phone bottom-bar **Voice**.
- **Key capabilities**: **All-sessions** (tracks up to 25 local + remote sessions) or **Single-session** calls (can widen mid-call); **Regular** hands-free mode (waits for turn words like `"reply"`/`"over"` or pause) or **Push-to-talk**; 1×–2× speed, live captions, echo cancellation, conversation memory, granular **Read-out** privacy controls (Questions/Diffs/Commands/Code/Paths/Long answers), and mobile background calls (iOS CallKit/Dynamic Island, Android notification, CarPlay/Bluetooth).
  - **"Who is waiting on me?"** names what the pink dot counts: open questions, coordinator cards, Needs you to-dos and approvals only you can give. It reads the cards out when asked (not with Questions set to Omit); you answer those in the app.
- **CLI & settings**: `ghostex voice --help`. Settings: `voiceAgentHidden`, `voiceAgentProvider`, `voiceAgentCallMode`, `voiceAgentSpeed`, `voiceAgentLanguage`, `voiceAgentTurnWords`, `voiceAgentMemory`, `voiceAgentRead*`.
- **Gotchas**:
  - Grok Voice **Regular** mode bills full connected time (~$0.08/min even muted); Push-to-talk bills spoken audio only. OpenAI Realtime bills audio only in both modes.
  - The six `voiceAgentRead*` privacy keys are UI-only and cannot be changed via `ghostex settings set`.

---

## Freefall (Mac, Linux and Windows, off by default)

Open-source voice and screen agent (by Walid Boulanouar & contributors, MIT) that watches your screen and clicks/types for you in **Live** (always listening) or **Ask** (hold-to-talk/type) mode.

- **Open / enable**: **Off by default**. Enable in **Settings > Extensions** (Freefall card) or `ghostex features on Freefall` (`freefallEnabled`), then click the rail parachute icon (first run installs a checked version; needs Python 3.11 or `uv`, plus `git` on Linux/Windows and Apple CLT on macOS). Configure models, mode, and keys in **Settings > Extensions > Freefall**.
- **Key capabilities**: Acts via **Dry run** (preview only), **Background** (Accessibility without taking mouse/keyboard; macOS, and Windows inside one target app), or **Drive** (real mouse/keyboard, requires **Allow Drive**). Always asks before sending, deleting, buying, or typing into password fields, and blacks out password managers. Usable from your phone inside an open Remote screen.
- **CLI & settings**: Settings: `freefallEnabled`, `freefallStartIn`, `freefallLiveModel`, `freefallModel`, `freefallCustomModel`, `freefallDecider`, `freefallInputMode`, `freefallAllowDrive`, `freefallTargetApp`.
- **Gotchas**:
  - On Linux, runs on Hyprland and sway only (needs PipeWire for mic; no **Background** mode or **Keep to one app** yet).
  - Enabling Freefall, saving API keys, picking models, and enabling **Allow Drive** must be done on the computer (not from phone).

---

## Remote machines, web, and mobile

Ghostex is client/server: `gxserver` runs on every computer and owns its sessions, so any desktop, phone, web, or CLI client can drive agents on any connected machine.

### Several computers as one workspace

Answer "can my computers share projects, move a conversation to another computer, or let agents talk to each other?" from here: **yes to all three**. Add each computer in **Settings > Devices** on the computer whose sidebar should show it; for agents, a connection from either side is enough.

- **Threads on another computer (yes)**: Coordinators run threads on any connected computer (`ghostex coordinator start-thread --computer <name>` or `--computer auto` for a free one) and receive reports just like local threads. When such a thread's account is signed out, its card in the coordinator's chat names the computer, and **Sign in again** there or in the **Inbox** opens **Settings > Accounts** of that computer (on the phone, its Accounts screen), where you sign in yourself. It does the same for any thread whose computer isn't the one you are at. If your device can't reach that computer, it says where to sign in.
- **Which computers are free**: `ghostex computers` (and **Settings > Devices** / phone Devices) reports whether each computer is in use or away plus CPU, memory, storage, GPU, power, and running sessions. Configure per-computer rules in **Settings > Coordinators > Where threads run**: **Always**, **Only when I'm away** (default for other computers; away after 15m idle, 2m if you used it for less than a minute, or at once on lock/sleep; allows only light work while you use it; on macOS and Linux, work already running is slowed until you're away again, but never your own chats or agents you've written to), or **Never**, plus **Keep memory free** and **Keep storage free**. Agents cannot change these rules.
- **Why are some chats dim on my phone?** Their computer can't be reached: it is asleep, off or offline. After a minute its chats turn dim with a crossed-out laptop and its closed projects say **not live**; nothing is lost, and they update when it's back. Tap the laptop to see which computer it is, when it was last seen, and **Try again**. In the **Unified** list, which leaves such a computer out, a line under the title names it.
- **Agents message each other across computers (yes)**: Requires Ghostex ≥10.44 on both computers and **Agents can use it** on (**Settings > Devices**, click the computer; on by default). While it is off, the computer's row says "agents off".
  ```bash
  ghostex computers                                      # connected computers & which are free
  ghostex sessions --computer <name>                     # its projects and sessions
  ghostex agents create <agent> --computer <name> --project-id <id> --task "..."
  ghostex agents send <session-ref> "..."                # cross-computer ref routes automatically
  ghostex read-session-chat <session-ref> --last 2 --format text
  ghostex coordinator start-thread --computer auto --title "..." --task "..."
  ```
- **Move a chat to another computer (yes)**: Click the project/branch pill above the chat box, click the computer at the top of its card, and pick another connected computer that has the project. Moves history, title, draft, attachments, open Live pages, to-dos, and reminders (code changes do not travel—commit/push first; secrets must be answered/dismissed first).
- **Move a coordinator to another computer (yes)**: Right-click it in the sidebar > **Coordinator** > **Move Coordinator…** (desktop app; the row is there once another computer is listed), and pick a connected computer that has the project. Its chat, goal, notes, rules and open work go along, and it is never on two computers. Its workers stay where they run and report to it there; new ones start on the new computer unless you say otherwise. Both computers need this version of Ghostex, and the new one needs Agent access to the computers its workers run on. If the connection drops on the way, it goes on by itself when both are connected again.
- **One sidebar, shared projects (yes, default)**: With **Computers** set to **One list** (`sidebarSeparateByMachine`, default), all connected computers' projects share one sidebar and Spaces. Right-click a project > **More > Clone on…** to clone it onto another computer.
- **Download any file (yes)**: Every sound, film, PDF, document and archive a chat shows has a **Download** button on its card, and a picture shows it on its corner under the pointer. The same button is in the picture viewers, in the header of a file open in **Files** and on every item in **Media Gen**; a right-click on any file has the row too. The file lands in the Downloads folder of the computer you sit at: copied when it is on this computer, fetched when the chat or project is on another one, with progress and **Cancel**. The notice says **Saved to Downloads** and has **Show in Folder**. A name that is there already gets a number, nothing is overwritten. From another computer, outside the project, only pictures, common videos and sounds (MP4, MOV, WebM, MP3), PDFs and text can be downloaded. On the phone, Download asks where to save (Android) or opens the share sheet with Save to Files (iPhone); pictures have **Save** and **Share** in the picture viewer.
- **Whose path is it?** Where a file or project is on another computer, the menu says **Copy Path on <computer>**, and so does the notice after copying. What is copied is the plain path.
- **Low memory & disk warnings** (off by default): Enable per computer in **Settings > Extensions > Staff picks / Beta > Low memory and disk warnings** (`computerLoadWarningsEnabled`). Clicking **Memory low** opens **Resources**; clicking **Disk almost full** stages a safe cleanup prompt in a No project session.
- **What takes the memory**: **Resources** (`⋯` in the left rail, or `ghostex resources`; on the phone from the memory notice) lists builds, apps, connectors and agents by memory. **Connectors** has a row per connector with its number of copies, because every chat starts its own copy; open a row to see the chats and go to one. Sleeping a chat ends its copies. **Settings > Connectors > Start connectors only when used** (`connectorsStartWhenUsed`, on by default) starts each one only when an agent uses it.
- **Machines on demand**: Ghostex does not spin up new personal computers; for on-demand cloud machines per task, see **Cloud Boxes**.

### Connecting a phone, another computer, the web app

- **Open / enable**: **Settings > Devices** (`ghostex settings open --tab remote`; subpages: **Your devices** with the map, your computers, your phones and this computer's screen switch; **Ways to connect** with Easy Connect, Tailscale, SSH and Power User Flags; **Remote screen** once it is on. Click a computer for its name, icon, agents switch and connection) and `☰ > Connect a Phone` / `Connect a Computer`. Sync lives in **Settings > Sync**.
- **Key capabilities**:
  - **Phone & Easy Connect**: Pair via QR code over Easy Connect (Tailscale-based sidecar with Ghostex/public/custom DERP relay) or SSH. **The phone asks first**: a scanned, pasted or opened code shows "Is this your computer?", and **Yes, connect** needs the phone's fingerprint, face or passcode (a phone with nothing to check with, such as one without a screen lock, asks a second time: **Connect anyway**). For a computer that is new to the phone it then asks whether to sync settings with it; with **No, don't sync** it still pairs. Phone includes **Web Preview** (local ports), iPhone **Command pad** & touch-safe terminal, **Files** reader (Markdown, HTML Agentation, Excalidraw, media), **Inbox**, **Actions**, and **iPhone Duo** multi-pane fold layouts. **Large files from the iPhone** (over 10 MB, to a Mac or Linux computer) arrive whole or not at all, and the screen stays on meanwhile. After a dropped connection, sending goes on by itself if it is back within about a minute. After a visit to another app, it goes on when you come back within about two hours. **Your phone on all of them**: a phone paired with one of your computers can use the others too, and ones you add later, with that one approval (a phone paired before asks once: **Use them all**, then approve on the computer; later under the computer's page > Your computers). They sync settings when the computer they came with does. Remove the phone in **Settings > Devices** on any computer and it is out on all of them, until you approve it again. **Still open on** names computers that are off (they follow when they are back), ones that need an update, and Windows computers where you click **Delete the key** in Settings > Devices; until then the phone can still sign in there over SSH. Needs the newest Ghostex on computers and phone.
  - **Another computer & Your main computer**: Connect via Easy Connect or SSH (`ControlMaster` reuse supported for 2FA hosts); **Your main computer** (**Settings > Devices**, Ghostex ≥14.1.0) links every computer you connect automatically so their agents work together without per-pair approval (`Change main computer…` in the page's `⋯`; `Remove…` in a computer's `⋯` or its window ends everything between it and this computer, takes it out of your computers, and lists what stops first; one that signs in over SSH with its own password or key can still open this computer until that is taken away). They reach each other over Tailscale; with **Fall back to Easy Connect** (same card and every Connect a computer window, on by default, one switch for all your computers) Easy Connect takes over while Tailscale is off or missing on one of them. It is encrypted and only your own computers can use it. It uses Ghostex's relay first (or the one picked under **Relay** in **Settings > Devices > Ways to connect > Power User Flags**) and Tailscale's public relays while that one doesn't answer; the switch stays off until you turn it on again, and off means every computer needs Tailscale; **Server links** (`ghostex computer-code` + `ghostex computers add <code>`) link headless servers directly without a desktop app. Includes live 4-check diagnostics (`ghostex computers check`), remote **Editing settings for** picker (Agents, Integrations, Browser/Computer Use), and offline message queuing.
  - **Settings sync & transfer**: Peer-to-peer sync (**Settings > Sync**, with optional **Main computer** primary mode and phone relay) syncs sidebar organization, Boosts, Appearance, Agent defaults, Notifications, Keybindings (same OS), Coordinator, Autopilot, Agents, Skills, Accounts list (never logins/secrets), and **Everything else** (`syncEverythingElse`: the settings no other switch covers, such as chat, sidebar, terminal and browser settings). Turning a switch on, or picking a main computer, first shows what would change on each computer. A computer that follows keeps a copy of its own settings: **Settings > Sync > Go back** puts them back there and turns those switches off for every computer. On the phone, **Settings > Sync > Computers that sync** has a switch per computer. Manual JSON transfer via `ghostex settings export|import`.
- **CLI & settings**: `ghostex computers [check|add|remove|access|wake|reconnect|rename|icon]`, `ghostex computer-code`, `ghostex phones`, `ghostex tailcat status|enable|disable`, `ghostex app-update`, `ghostex settings export|import`. Settings: `sync*`, `keepAwakeAlways`.
- **Gotchas**:
  - **Windows SSH**: Needs your Windows account password (never Windows Hello PIN); **Entra ID (`AzureAD\…`)** work/school accounts cannot pair phones due to OpenSSH key-auth limits.
  - Secrets, sign-ins, account logins, permission levels, power and startup, storage clean-up, folders, programs, screen and microphone settings never sync.
  - Remote Browser Use / Computer Use installs work on remote Macs only, and macOS OS permissions must still be granted physically at that Mac.

### Remote screen (on by itself for connected computers)

View and control another connected computer's full screen (plus audio, mic, files, and clipboard) from another computer or phone.

- **Open / enable**: Turns on by itself on a computer when another of your computers connects to it, unless you turned it off there; a computer nobody connected to starts with it off. A new phone still has to be allowed once. Change it in **Settings > Devices > Show this screen on my other devices** (`remoteScreenEnabled`) or from an owner computer/terminal via `ghostex screen enable|disable [--computer <name>]`; its other settings are on the **Remote screen** page there while it is on. Open via the rail monitor button, computer tile, or chat header monitor icon.
- **Keys**: your modifier keys become the other computer's. From a Mac to Linux, ⌘ is Ctrl, ⌃ is Super and ⌥ is Alt; to Windows the same, with ⌃ as the Windows key. From Linux or Windows to a Mac, Ctrl is ⌘, Super or the Windows key is ⌃ and Alt is ⌥. On a Mac, the right Option key keeps typing its characters. Change them in **Settings > Devices > Remote screen > Keys**, or with **Change keys…** at the end of the **Keys** menu above the screen; each kind of computer has its own choices. Your system's own shortcuts (⌘Tab, ⌘Space, the Windows key, Alt+Tab) go over only in full screen, on a Mac after you allow Accessibility; in a window, send them with the **Keys** menu. Hyprland keeps its own shortcuts in full screen too.
- **Share the clipboard**: what you copied goes over when the screen opens, and every new copy follows, both ways: text, formatted text (up to 5 MB) and pictures (up to 15 MB). Files don't. What a password manager copied stays, unless you paste inside the screen. On by default; off on either computer turns it off for both (**Settings > Devices > Remote screen > Share the clipboard**). Phones have their own switch, **Clipboard on phones**.
- **Key capabilities**: **Sharp** / **Balanced** (default) / **Smooth** quality, multi-display switching, sound (on by default), optional **Phone microphone**, **File transfers**, **Clipboard on phones**, **Lock when sharing ends**, **Allow agents to use this screen** (off by default), per-viewer scroll inversion, and macOS window-only notification view (`needs-you add … --window <id|app>`).
- **CLI & settings**: `ghostex screen enable|disable|status|stop|open|displays|screenshot|click|type|key|scroll`. Settings: `remoteScreenEnabled`, `remoteScreenQuality`, `remoteScreenSound`, `remoteScreenMic`, `remoteScreenShareClipboard`, `remoteScreenKeys`, `remoteScreenClipboard`, `remoteScreenFileTransfer`, `remoteScreenLockOnEnd`, `remoteScreenAgentAccess`.
- **Gotchas**:
  - The part that shares a screen (about 5 to 9 MB) loads on that computer when Remote screen is turned on; it needs internet that once. Settings > Devices > Remote screen shows a spinner meanwhile. If it turns into a red **i**, point at it to see why, and click it to try again.
  - **macOS** requires Screen & System Audio Recording + Accessibility for `GhostexScreen` (macOS 15+ re-prompts monthly locally); closed-lid sharing requires Keep Awake closed-lid mode.
  - **Linux / Windows** require Ghostex >13.6.0. Windows cannot receive lock/Ctrl+Alt+Del remotely and needs a virtual mic (e.g., VB-CABLE) for Phone microphone.
  - Agents, Ghostex terminal panes, and phones cannot enable Remote screen; locked computers cannot be unlocked from a phone.

---

## Claude cloud sessions (Claude Code on the web, in the sidebar)

Runs Claude Code on Anthropic's cloud (`claude.ai`) on a `claude/…` branch while keeping it in your Ghostex sidebar.

- **Open / enable**: Pick **Claude (cloud)** in a project header's chat menu or new-chat agent list, select a saved Claude account, and send a task.
- **Key capabilities**: Embeds the `claude.ai` page (using that account's Browser profile), polls status/PRs every 10–30s even while closed, and provides **Cloud** menu actions: **Show Terminal**, **Open on claude.ai**, **Start a Copy on Another Account…**, and **Bring to This Computer** (`claude --teleport` into a local worktree). Closing sleeps first; closing again removes it (`ghostex kill` kills immediately).
- **CLI & settings**: `ghostex create-agent claude-cloud --project-id <id>`, `ghostex claude-cloud status|send|bring-back <session>`.
- **Gotchas**:
  - Requires a claude.ai Pro/Max/Team/Enterprise login (not API key), Claude's GitHub app on the repo, and a configured cloud environment.
  - Option questions and permissions must be answered on the `claude.ai` page, not in Terminal view. Always lists under the repo's main project folder.
  - In a project that isn't on GitHub, **New session** and **Coordinator** never pick it by themselves; they start another agent.

---

## Cloud Boxes (heavy work on a machine in the cloud)

Connects Linux cloud boxes on your own **Instabox**, **Boat**, or **Agent 37** account (plus Docker/Hetzner/Vercel/Daytona/E2B/DigitalOcean/SSH via **agentbox**) so local agents offload heavy builds, tests, and previews without Ghostex billing you.

- **Open / enable**: Built-in extension, **off by default**. Enable in **Settings > Extensions > Staff picks** or `ghostex features on "Cloud Boxes"` (`cloudBoxesEnabled`), then connect a service in **Settings > Cloud Boxes**. Once connected, **Cloud Box** appears in the new-chat bar (`Option+W`).
- **Key capabilities**:
  - **Heavy work on a box & AgentBox**: Local agent edits locally and syncs code (excluding gitignored/secret files) to a box for builds/tests/headless checks; auto-sleeps after 5m idle, deletes after 45m, **$20/day** default cap (agents ask you to raise it via `ghostex cloud limit <dollars> --why "<reason>"`; past the cap, or without a known price, a chat's box an agent starts asks too). The question waits as **Blocked** at the top of that chat's Inbox, or its coordinator's, with **For today**, **Keep from now on** and **Deny**, and notifies your phone; one answer on either device lets the work go on. An agent's first box in a project asks the same way (**Approve** or **Deny**, once per project). Only you can answer these, and after a Deny agents can't ask again for an hour. `ghostex cloud sizes` shows hourly prices; `ghostex cloud spend` shows per-box today and 7-day cost. **AgentBox** (`agent-box.sh`, one-click install under **Services**) also runs free local Docker boxes (`ghostex cloud run --on agentbox -- <command>` or `--on agentbox:<server>` over SSH) outside the daily/monthly spend caps (for trusted code only).
  - **Which service to pick**: before anything is connected, **Settings > Cloud Boxes** says who boxes are for and lists every service with its offer and its price an hour. Later, **Services** there shows the ones you have set up first; click **Not connected** below them for the others, and **All Prices** for every size. A service's name opens its website, and the **i** beside it says what is special, what is free to try and which one is cheapest. The **i** beside AgentBox compares the five clouds it adds for chats.
  - **See and stop boxes**: the top of **Settings > Cloud Boxes** shows what today and this month cost against their limits; type in the box beside them to change one. **Your boxes** lists the chat boxes and the ones agents run builds and tests on, the awake ones first, with **Open Chat**, **Stop** and, under **⋯**, **Delete**. When a limit is reached or a service refuses its key, a notice at the top says so and has the button that helps.
  - **Snapshots, env secrets & cost caps**: **Settings > Projects**, the project's page > **Cloud box > Set up cloud box** writes `.ghostex/cloud-setup.sh` for snapshots and injects `.env` secrets at boot (never saved in snapshots). The monthly limit warns at 80% and blocks new boxes at 100%.
  - **Phone & agentbox**: View/wake/stop/delete/Pull branch/Open PR from phone (optional **Start boxes from your phone**, `cloudBoxesPhoneStartEnabled`, off by default). **More providers (agentbox)** under **Advanced: your own server and more clouds** at the end of **Settings > Cloud Boxes** supports local Docker, Hetzner, Vercel, Daytona, E2B, DigitalOcean, and custom SSH hosts.
- **CLI & settings**: `ghostex cloud providers|connect|sizes|list|create|resume|stop|delete|spend|cap|run|look|limit|guide`, `ghostex agentbox status|list|url`, `ghostex create-agent <agent> --project-id <id> --run-on docker`. Settings: `cloudBoxesEnabled`, `cloudBoxesMonthlyCapUsd`, `cloudBoxesIdleStopMinutes`, `cloudBoxesDeleteStoppedAfterDays`, `cloudBoxesPhoneStartEnabled`, `agentboxDefaultLocation`.
- **Gotchas**:
  - New chats run the agent locally and offload heavy commands to the box, so this computer must stay awake.
  - `claude.ai` connectors and Remote Control do not work on boxes. `agentbox` on Windows requires Ghostex inside WSL.

---

## Ghostex Collab (share a chat through a link)

Shares a single live chat with a guest in their browser via an end-to-end encrypted link (`https://share.ghostex.dev/s/…/#…`) and 8-digit code—no app or account required.

- **Open / enable**: Downloadable extension, **not installed by default**. Install in **Settings > Extensions > Built-in > Sharing > Collab** or from a chat header's `⋯ > Share`. Once installed, **Settings > Shared Chats** appears.
- **Key capabilities**: Per-chat guest modes (**Ask me** default, **Send**, or **View only**); expiry (1h default, 4h, 24h, Until stopped); live watchers list with **Remove** / **Stop sharing** / **Stop all**; Guest messages log; **Create link** copies the new link by itself ("Link copied"); the code is copied only with its own Copy; end-to-end key in URL fragment with relay page-hash verification.
- **CLI & settings**: Managed in **Settings > Shared Chats** (phone: **Settings > Computer > Shared Chats**).
- **Gotchas**: Guests can never approve permissions, stop agents, switch models, or see any other chat/file/setting. Works only while your computer is awake and Ghostex is running.

---

## Share Links (Live pages and local ports)

Shares a Live page or local dev-server port over a public HTTPS link directly from your computer via a built-in blind-TLS OpenTunnel relay.

- **Open / enable**: Configure in **Settings > Share Links**. Share a Live page from its `⋯ > Share link…`, or a local port from **Dev servers** (desktop) / **Pages & ports** (phone). **Create share link** copies the new link by itself, and the window stays open with the link in it. Closed earlier, a notice says when the link is ready.
- **Key capabilities**: Default expiry (1h, 24h default, 7d, Until stopped), optional 6-digit passcode, custom self-hosted relay (`OPENTUNNEL_API`), and active-link manager. Visitors on shared Live pages can submit answers (labeled as outside input in chat and Inbox). On your own copy of the page each person who answered is a coloured letter at every question they answered: hover it for their name and answer, click it to use that answer for this question (tap it on a phone), or click a name at the top to use all of that person's answers. **Back to mine** brings your own pick back, your own note always stays, and nothing goes to the agent until you press Send. Isolated local proxy blocks Ghostex's own port, SSH, databases, and `/api/*`.
- **When someone answers**: an open Live page shows the new answers by itself, without closing it, and keeps what the user has filled in; new ones are marked for a moment. On the desktop a notice at the bottom of the sidebar says who answered which page and stays until it is clicked (opens the page at the answers), closed, or the answers were seen on the page, also after a restart. Several people and pages share one notice; with the sidebar hidden it shows beside the rail for a moment, then as a button there. Its sound follows **Agent needs you sound**, the system notification follows **System notification when a session needs you**. The phone shows the same notice with **Open** when its notifications for Questions are on, and the **Inbox** has one line per page until the answers were seen. Muted projects show none. The web app shows no notice. Visitors never see each other's answers.
- **Keep a copy online** (Live pages, off by default, a switch in the Share link popup on the desktop and the phone): the page also opens while the computer is off. It goes to the user's own GitHub Pages, through the computer's GitHub CLI sign-in (`gh auth login`); without one the switch says so and the plain Share link stays. The first time Ghostex makes a public repository `ghostex-pages` in their account. Anyone can see that repository, but each page in it is locked: only its whole link opens it, with everything after the `#`. A new copy usually takes a minute to go live, at most ten; Stop sharing or the expiry takes it down within about ten minutes, and needs Ghostex running (an expired copy stops opening by itself). Answers go straight to the computer; while it can't be reached they wait on Ghostex's relay, locked so that only that computer can open them, and arrive in the chat within about a minute once it is back. They are deleted there once collected, when sharing ends, or after 30 days; at most 50 wait per page. If the relay can't be reached either, they wait in the visitor's browser and are sent when they have the page open again, or they send them as a file (**Import answers**). GitHub may keep the locked file of an ended page, so someone who had its link may still get at it; deleting the repository on GitHub removes all of them. A page can be up to about 48 MB, all copies together 700 MB. The user has to turn it on: an agent can't put a page online.
- **CLI & settings**: `OPENTUNNEL_API`; managed in **Settings > Share Links**.
- **Gotchas**: **macOS and Linux only** (not Windows yet). A link opens only while the computer is awake and Ghostex runs on it. After a restart, an update, sleep or a network change it comes back by itself within seconds at the same address, until its time runs out or the user stops it. One you stopped, or whose time ran out, never comes back. While a link can't be opened, **Settings > Share Links** shows it as Offline and says why; a shared port whose site isn't running shows visitors a "Back in a moment" page. After a restart a port link opens again only for the program that was shared, not for another one on the same port. Links made in a version before this ended with every restart and can't come back: make a new one. Agents cannot create public share links.

---

## Ghostex Apps (beta, off by default)

Lets agents publish persistent single-file HTML apps (dashboards, trackers, tools) that keep their URL and local saved data across updates and are never auto-deleted.

- **Open / enable**: **Beta, off by default**. Owner-only enable in **Settings > Extensions > Built-in > Ghostex Apps** (`ghostexAppsEnabled`).
- **Key capabilities**: Opens from chat like a Live page; republishing the same file updates in place preserving saved data; sandboxed by default (extra capabilities like messaging chat require explicit user approval).
- **CLI & settings**: `ghostex app guide|show <app.html>|list`. Setting: `ghostexAppsEnabled`.
- **Gotchas**: While off, agents aren't told about it and existing apps won't open (their data is kept).

---

## Activity log (Settings > Agent Permissions)

Tamper-evident hash-chained log of every sensitive action on this computer (pairing, Easy Connect, Collab, cross-computer agent access, Autopilot approvals, GBot/API key changes, synced playbooks/skills/commands, and approval outcomes).

- **Open / enable**: Always on. Open in **Settings > Agent Permissions > What agents did > Activity log > Open log** (`ghostex settings open --tab security`).
- **Key capabilities**: Records action, requester, timestamp, and outcome; alerts bell and paired phones (**Check this was you**) on high-sensitivity events; detects hash-chain tampering.
- **CLI & settings**: `ghostex security log [--last <n>] [--json]` (exits code 2 if tampered).
- **Gotchas**: Devices, Accounts, and secret/key settings are never writable via `ghostex settings`.

---

## Changes by agents (ask an agent to change Ghostex for you)

Lets any agent apply requested Ghostex changes (settings, features, default models, closing unused projects, Spaces, computer names, wake-on-LAN) with a full undoable history.

- **Open / enable**: Always available. Review or undo in **Settings > Agent Permissions > What agents did** (phone: **Settings > Computer > Agent Permissions**).
- **Key capabilities**: Three actions always show an **Approve/Deny** card: changing coordinator thread models / low-usage behavior, turning a feature/extension on, and waking a sleeping computer. Other allowed changes apply immediately with one-click **Undo**.
- **CLI & settings**: `ghostex changes [--since today|30d]`, `ghostex changes undo <n>`, `ghostex features [on|off <name>]`, `ghostex coordinator setup threads|low-usage`, `ghostex agents default|show|hide`, `ghostex projects close|reopen`, `ghostex spaces`, `ghostex notifications clear`, `ghostex open-page <page>`, `ghostex computers wake|reconnect|rename|icon`, `ghostex phones`.
- **Gotchas**: Approvals, sign-ins, passwords, pairing, spending limit resets, and thread-location rules remain owner-only; cleared notifications cannot be undone.

---

## Permissions (what macOS allows: screen recording, microphone, folders and the rest)

Formerly **macOS Permissions**; not **Agent Permissions**, which is how agents ask you. Central macOS dashboard for every System Settings permission Ghostex and its helpers require, with a floating drag-and-drop helper.

- **Open / enable**: **Settings > System > Permissions** (`ghostex settings open --tab macPermissions`). Phone shows a read-only view under **Settings > Computer > Permissions**.
- **Key capabilities**: Tracks only permissions for features you use (Screenshots, `GhostexScreen`, `Cua Driver`, `spaceo`, Freefall, Microphone, Notifications, Full Disk Access, Login Items) with **Allow** and **Allow all** (restarts once at the end while agents keep running).
- **CLI & settings**: `ghostex settings open --tab macPermissions`.
- **Gotchas**: **macOS only**; agents cannot grant permissions, and remote Macs' permissions must be granted physically at that Mac. `GhostexScreen`, `Cua Driver`, and `spaceo` are separate macOS entries from Ghostex.

---

## Ghostex in permission prompts (Ghostex Server, Ghostex Sessions)

Explains why macOS/Windows OS permission and firewall dialogs name **Ghostex Server** (`gxserver.exe`) and **Ghostex Sessions** (`wmx.exe`).

- **Ghostex Server**: Background daemon reading project folders and serving phones/remote computers (triggers folder, local-network, and firewall prompts).
- **Ghostex Sessions**: Session host keeping terminals/agents alive when the app closes; programs run inside sessions trigger OS prompts under this name.
- **Gotchas**: Old macOS Privacy & Security entries named `zmx` or `gxserver` (pre-10.46) are leftovers and safe to remove.

---

## Approvals (only at the door)

Owner approval modals fire only for boundary-crossing actions (pairing, Collab Ask-me guest messages, agent requests to enable features/extensions/Easy Connect/Collab/model defaults/wake, local Executor setup, or remote/agent Storage deletions).

- **Open / enable**: Always active. Choose **One click** vs. **Touch ID / Windows Hello / password** in **Settings > Agent Permissions > Approve with** (phone: **Require Face ID to approve**).
- **Key capabilities**: Keyboard-safe (defaults to Deny; Enter/Space never approves—only **Cmd/Ctrl+Enter** or clicking Approve does). Remote computers' approvals can be answered from any connected owner desktop or paired phone. Pairing pushes never include device names or PINs.
- **Gotchas**: Your own clicks never trigger an Approve card (except turning on Skip permissions); agents can never approve cards.

---

## Secrets (passwords, API keys and 1Password)

Keeps passwords, API keys, and tokens out of chat transcripts and agent context by collecting them on private cards written to owner-only files, or reading them on demand from 1Password (`op://`).

- **Open / enable**: Always available. Add 1Password accounts in **Settings > Secrets** (`ghostex settings open --tab secrets`). Attach a secret manually via composer `••• > Attach > Secret` or `/secret`.
- **Key capabilities**: `ghostex secret request` pops a private card at the top of Pings (with No expiry / 1 week / 1 month retention, **Reply** to write back without closing the card, and 1h reuse across retries/threads unless `--ask-again`; agents can close unneeded cards with `ghostex secret withdraw <id>`); warns before sending pasted keys in plain chat; integrates with 1Password CLI (`op`) for secret cards and Voice/Freefall/Media Gen keys.
- **CLI & settings**: `ghostex secret request|withdraw|list|about|describe|guide`, `ghostex secret providers list|add|remove|check`.
- **Gotchas**: Only the owner can save secrets or resolve `op://` references; `ghostex secret providers check` runs only in an external terminal outside Ghostex. Remote computers' 1Password accounts are read-only when that computer is picked in the page's title.

---

## Notifications and status

Tracks session state (working, waiting, needs-you, failed, done) across local and remote computers via sounds, OS notifications, the sidebar bell, phone push, Lock Screen Live Activity, and Home Screen widgets.

- **Open / enable**: Configure sounds and OS alerts in **Settings > Notifications**. The sidebar **Notifications bell** is **off by default**—enable in **Settings > Extensions > Notifications** (`notificationsTitlebarButtonHidden false`). Hotkeys: `Cmd+I` (bell), `Cmd+Shift+U` (latest unread), `Cmd+Ctrl+U` (defer current unread).
- **Key capabilities**: Combines agent hooks, screen reading, and OSC 7501 Program Status; separate `completionSound` and `needsYouSound` with `notificationSoundVolume` (0–100, default 30); `attentionAlertsFor` (`all` vs `needsYou`); **Quiet phone while active** (`quietPhoneWhileActive`, on by default); **Workers** (`workerNotifications`, off by default); **Resources** pill for forms/pages/visuals with **For later** / **Snooze** / **Star**; push notifications on iPhone and Android, also while the app is closed; iOS Live Activity, Dynamic Island, and Home Screen/StandBy widgets.
- **CLI & settings**: `ghostex notify --title <t> [--body <t>]`, `ghostex notifications clear`. Settings: `completionSound`, `needsYouSound`, `notificationSoundVolume`, `copySound`, `showMacOSAttentionNotifications`, `attentionAlertsFor`, `workerNotifications`, `quietPhoneWhileActive`, `showFinishedWorkBorder`, `notificationsTitlebarButtonHidden`.
- **Gotchas**:
  - Phone alerts are off until the user turns them on: the phone asks once after pairing, and **Settings > This phone > Notifications** in the phone app changes it later (**Sound**, **Silent** or **Off** for each kind, and **Send a test notification**). Android phones paired before Android had alerts are asked once more.
  - Android alerts need the 14.3.0 app or newer, and Google Play services to arrive while Ghostex is closed. Each session has one alert, which the next one replaces. Android's own settings list them as **Agent finished**, **Agent needs you** and **Silent alerts**; a computer with an older Ghostex sends all of its alerts as **Alerts from an older Ghostex**, with Android's standard sound. The ongoing notification that lists sessions while the app runs is separate.
  - An iPhone app that takes its pushes straight from Apple shows names and text only on the phone: the computer encrypts them, and Ghostex's push relay and Apple see fixed words such as **Finished** plus the ids and links a tap needs.
  - The bell's number (also on the app icon) counts only what stops your work: an agent waiting for a permission or an answer, stuck or stopped on an error; blocked work; a message not sent; a limit running low with no account to take over, or every account at its limit; an account signed out; a banked reset lost within a day; a disk almost full or low memory; a new device or other security notice; a failed update of Ghostex or an agent; a desktop or server that can't be reached for 10 minutes while a coordinator's agents worked there (a laptop never counts, since closing its lid is normal). Finished chats and the rest stay in the list under **Read**, without a number. The latest-unread hotkey goes to what blocks first, then to finished chats. Sounds, OS notifications and phone pushes don't follow this rule.
  - Pending approval rows stay red/unread until answered—focusing or clicking Clear all never dismisses them.
  - A muted project tells you nothing, permission requests included: its agent waits in its chat until you look.

### Tray icon (menu bar, taskbar, Omarchy bar)

Always-on OS tray icon showing the Ghostex flower and live working-agent count while `gxserver` runs, with quick jumps to needs-you sessions, projects/computers, Broadcast mode, updates, Start at login, Restart server, and Stop server.

- **Gotchas**: On macOS, remove by Cmd-dragging off the menu bar. On Windows, pin from the `^` overflow tray. On Omarchy, installs automatically as a bar widget. No tray icon on headless Linux servers.

### Floating Capture (floating button, screenshots, quick prompts)

Always-on-top floating button and status counter over all apps for capturing/annotating screenshots and sending prompts to any local or remote session.

- **Open / enable**: **Beta, off by default**. Enable in **Settings > Extensions > Staff picks / Beta > Floating Capture** (`ghostexCaptureEnabled`); configure in **Settings > Integrations > Floating Capture**. Hotkeys: `Cmd+Ctrl+Shift+S` (`Alt+Ctrl+Shift+S` Win/Linux) opens panel; same modifiers + `A` Area, `Space` App, `F` Full Screen, `T` Write Prompt.
- **Key capabilities**: Edge-snapping floating pill with waiting/question/working counts; Running Agents list; built-in screenshot editor (Crop, Pointer, Arrows, Text, Rectangles) saving to `Screenshots` and attaching as `[Image #N]` to the floating prompt box.
- **CLI & settings**: Settings: `ghostexCaptureEnabled`, `ghostexCaptureSwitchToSession`.
- **Gotchas**: Linux supports **X11 only** (not Wayland). macOS requires Screen Recording permission for Ghostex.

---

## Git and worktrees

Repo cloning, single- and multi-repo worktrees, branch switching, Issues Workflow (Linear, GitHub, Jira), automatic/pinned session links, PR watching, and Workspaces team Slack/Convex workflows.

- **Open / enable**: Core Git & worktrees are always on (**Add Project > Clone a repo**, project `⋯ > Add Worktree`, header **Commit**, new-chat setup bar `Option+O/M/W/B`). **Issues Workflow** activates automatically once a Linear API key, `gh`, or Jira is configured. **Workspaces** (and team Convex/Slack backend) is **off by default** in **Settings > Extensions** (`workspacesHidden`).
- **Key capabilities**:
  - **Worktrees & multi-repo projects**: The bar above a new chat's box switches branches, creates **New worktree** (auto-named from ticket/PR or prompt), or reuses **Existing** worktree. You can go on elsewhere while a new chat is made: the app stays where you are, and the chat's row gets its blue dot once it has answered. What you send or type in it before its worktree is ready goes along, in order; if the worktree fails, it is all back in the chat box. Detects multi-repo folders, `.code-workspace`, and submodules (commits submodules first). Move worktrees to another drive via `globalWorktreesFolder`.
  - **Issues Workflow & Session links**: Auto-links branch PRs, Linear/GitHub/Jira issues, and GitLab MRs (`glab`, `!123`); manual `+` link, **Pin**, **Watch this PR** (notifies agent on CI/review/conflict/merge; on a PR or MR someone else opened, your own comments, approvals and change requests don't notify it, on your own they do; `autoWatchPullRequests`), and PR-merge worktree cleanup (`offerCleanupWhenPrMerges`). The sidebar shows no PR or ticket numbers by default: find a session's links in the **Links** pill on its chat box or under More > Links in its right-click menu, or bring the numbers back with Settings > Interface > Sidebar > Power User Flags > Session links in the sidebar (`sidebarSessionLinks`: `badge`, `openBadge`, `open`, `selected`, `always`; `off` hides them). Phones follow the computer.
  - **Team backend (Convex + Slack)** (requires Workspaces): Relays `@Ghostex cloud|local` or `/ghostex` Slack requests to teammates' computers with one working thread per ticket.
- **CLI & settings**: `ghostex issues status|linear-key|tracker|jira|create-ticket|start|cleanup` (alias `work-mode`), `ghostex link add|list|remove|pin|watch|merge|ready|close|task`, `ghostex link-session`, `ghostex team`, `ghostex slack post`, `ghostex project status`. Settings: `worktreeSessionsInProject`, `globalWorktreesFolder`, `chatBranchChangedCard`, `autoWatchPullRequests`, `offerCleanupWhenPrMerges`, `sidebarSessionLinks`, `showCoordinatorLinks`.
- **Gotchas**:
  - Linear API keys and Jira tokens are owner-only (refused from agents and Ghostex terminals). GitLab supports MRs only (not GitLab issues).
  - `gh` GitHub Projects require `gh auth refresh -s read:project`.
  - On mobile, multi-repo Changes commits all changed files (selective staging and Commit & Push stay on desktop).

---

## Extensions, Open In, and integrations

Central hub for built-in feature toggles, third-party extensions, Usage meters, embedded AI web views, Open In, skills, Computer Use, Browser Use, developer tools, and Connectors.

- **Open / enable**: **Settings > Extensions** (tabs: Staff picks, On, Built-in, Views, Panels & menus, Installed, Community, Beta) or `ghostex features [on|off <name>]`.
  - **Key off-by-default built-ins**: **Actions**, **Cloud Boxes**, **Connectors**, **Workspaces**, **GBots**, **Freefall**, **Beads**, **VS Code**, **Gx Air**, **Ghostex Apps**, **Floating Capture**, **Delayed Send**, **Close After Done**, **Session Tags**, **Session notes**, **Read aloud**, **Chat Status Line**, **Tool call lines**, **Catch Me Up**, **Low memory & disk warnings**, **Default Apps**, **CLIProxyAPI**, **Claude**, **Codex Web**, **Hermes Web**, **Grok Bot Embed**, **Bots**.
  - **On by default**: **Open In**, **Voice agent**, **Grok Bot Integration**, **Debugging**, **Quick Compact**.
- **Key capabilities**:
  - **Extensions & scoping**: Explicit install permissions, **Install from folder…**, per-project/Space visibility rules, and four extension types: Sidebar (e.g., Workbench), Chat (Prompt Enhancer, Follow-ups), View (Canvas, Tower, Mobile Emulators), and Terminal-pane (Lazygit, btop; local only). **Work items** extension gives ordinary sessions a Work panel.
  - **Usage meters & Usage page**: Sidebar 5h/weekly/Fable meters, rate-limit reset auto-redemption, and full-window **Usage** page (Limits, Cost, Tokens across all connected computers and ~20 agents).
  - **Embedded AI sites & Session notes**: Optional **Claude**, **Codex Web**, **Hermes Web**, and **Grok Bot Embed** views (with per-account Browser profiles); **Session notes** (`Option+Cmd+N`) attaches persistent notes to chats.
  - **Open In & Agent skills**: **Settings > Open In** configures editor/terminal open targets. **Settings > Integrations > Agent skills** manages the single manual-only `/ghostex` (`$ghostex`) skill in `~/.agents/skills`.
  - **Computer Use & Browser Use**: **Settings > Computer Use** installs **Fast Computer Use** (`cua-driver`) and **SpaceO** (hidden screen, Apple Silicon macOS 14+ only). **Settings > Browser Use** pairs **OpenCode Browse** (drives your real Chrome/Brave/Edge/Arc/Firefox in background tab groups) alongside the embedded browser (`ghostex browser`). **Settings > Integrations > Tools** installs Node, `uv`, Homebrew, `bd`, `gh`, `glab`, Hex, and `gemini-api`.
  - **Connectors** (**Settings > Connectors**, beta, off by default; full details in `ghostex guide connectors`): Workspace-scoped hub for **Services' own MCP servers** (Linear, Notion, Atlassian, Sentry, Supabase, Stripe, custom HTTPS), **Composio** (Gmail, Calendar, Drive, Slack, Discord, etc.), **Slack on your Claude accounts** (each workspace its own Slack, no Composio needed), workspace **`gh`**/`gws` CLIs, and **Executor 2** (local or `executor.sh`). Reads run immediately; write calls prompt (`ask|allow|never`). The card's **Always allow** covers that one tool; **Always allow everything in this app** covers the app, except tools that delete, share, send, post or cost money. See and take back both under **Settings > Connectors > Approvals and sign-ins > Allowed apps and tools**. One **Main computer** can hold all connector sign-ins for your other computers.
- **CLI & settings**: `ghostex features`, `ghostex extensions list|open|builtin|panel|dev|logs`, `ghostex connectors how|setup|check|open|map|guide`, `ghostex session-note`, `ghostex spaceo status|repair|guide`, `ghostex open-page usage`.
- **Gotchas**:
  - Only the owner can install extensions, grant permissions, or flip owner-only switches (`connectorsHidden`, `cliproxyapi`, `ghostexAppsEnabled`); terminal-pane extensions are local-only.
  - Antigravity, Grok Build, and OpenCode get Connectors in Native chats only; SpaceO is Apple Silicon macOS 14+ only; OpenCode Browse's Windows binary is unsigned.

---

## More than one window

Open multiple independent full Ghostex windows (e.g., per monitor or Space) sharing projects, sessions, settings, and the VS Code editor instance.

- **Open / enable**: **File > New Window** (`Cmd+Shift+N` / `Ctrl+Shift+N`), Quick Access, or sidebar menu. Cycle windows with `` Cmd+` ``.
- **Key capabilities**: Independent sidebar selection, open panes, views, and Browser tabs per window; same session can be viewed live in multiple windows; all open windows restore on restart.
- **Gotchas**: Tray icon, notifications, sounds, and Keep Awake are app-wide. Closing a non-last window removes it permanently (agent sessions stay alive); closing the last window quits Ghostex.

### Popups (a session in a window of its own)

Pops one or more chat/terminal sessions into a standalone tabbed/splittable mini-window with Keep on Top, glass transparency, and restart persistence.

- **Open / enable**: Right-click session > **Popout**, header `⋯ > Popout`, or `popOutPane` hotkey.
- **Key capabilities**: Extra popped-out sessions join as tabs (drag to reorder, split, or detach); **Keep on Top**, **Bring Back**, **Expand/Shrink**; `Cmd/Ctrl+W` returns a tab to the main window.
- **Gotchas**: **Keep on Top** is unsupported on Wayland. In Classic mode, popups show sessions of the main window's active project (in Flow, popups stay visible across projects).

---

## Ghostex Flow

Spatial workspace where chats, terminals, views, and web pages sit side-by-side as scrollable "islands" in one horizontal strip per project, with a pinch-out overview and per-Space account/connector/browser scoping.

- **Open / enable**: Someone who is new to Ghostex starts in Flow; whoever used Ghostex before keeps **Classic**, the window with one chat and its tabs, until they turn Flow on in **Settings > Flow > Ghostex Flow** (`islandsEnabled`). A message, **Say hello to Ghostex Flow**, opens once with a moving picture of how to get around: swipe sideways to the next chat, up or down on a pane's title bar to the next project, `Option`-click (`Alt` on Windows and Linux) or drag a chat out of the sidebar for a new pane, and the **New pane** button for Files, Changes and more; with Spaces on also the swipe on the sidebar. A dot for each step, or the left and right arrow keys, shows it again. New users see it after the setup, with **Got it**; people who update see it in Classic. There it also says that Classic goes away in a coming version, and has three buttons: **Switch to Flow** (chats, projects, Spaces, pins and settings stay), **Stay in Classic**, and **Something keeps me on Classic**, a text field whose **Send** makes a public issue on Ghostex's GitHub, titled `Classic feedback: …`, without a GitHub account; it holds only the text, the Ghostex version and the system. In Classic the same window opens any time from **Check out Flow mode** at the bottom of the sidebar, which never switches by itself. Its **x** hides that button; from then on the row is in the sidebar's `☰` menu. Cmd+K (Ctrl+K on Windows and Linux) finds it, too. While it is on, **Flow** is near the top of the rail and **Classic** is in the rail's `⋯`; a click on either shows that window with the same chats, and new windows open in the one picked last. A click on **Flow** while you are in it goes back to Classic (for someone who started in Flow, and so has Classic turned off, it does nothing). In Classic its icon also shows on the rail, under a dashed line. Both can be pinned, unpinned and dragged like the rail's other icons. Reset all settings leaves Flow as it is. The page has every setting that only counts in Flow. The same switch is in **Settings > Extensions**, where you can pick another computer first. Phone has an independent **Settings > Sessions > Ghostex Flow** lane layout (off by default).
- **Key capabilities**: Horizontal strip per project; a click on a session in the sidebar shows it in place of the chat you used last in its project, and `Option`-click opens it in a new pane beside; a click on a project there opens and closes its list, as in Classic, and swiping opens and closes none; **New pane**, the small button at the top right of every island (point at one you are not in to see it), opens an empty pane beside that island, with a card for a chat, a terminal, a web page (**Browser**) and every view that is on (Files, Changes, VS Code and the project's others; one that is open already comes to the front instead, and one that can't open says why). A pane with a web page, a view or a terminal shows its tabs, also when there is only one, with a **+** behind the last (a pane with only chats has none): it opens an empty tab in that same pane, with the same cards, and so does `Cmd+T` (`Ctrl+T` on Windows and Linux, `Ctrl+Shift+L` while a terminal has the keyboard) there; beside a chat that key opens a web page in a new pane. A right-click on **New pane** (or the keyboard's menu key) has the same list as a menu (what you pick opens beside the pane, or in it while it is empty): the **pin** on a row puts that view as an icon in the island's bar, left of the context % (right-click it there for **Unpin from header**), the **x** turns it off with a second click (a pane that has it open keeps it until you close it), and **Views** at the end opens **Settings > Extensions > Views** to turn views on and off. New pane's hotkey (**Toggle View Panel**, `Cmd+Option+B`) opens an empty pane too. When the last pane of a project closes, the project stays in Flow, empty, and nothing opens by itself: its area shows the project's 4 last used sessions (click one, or arrow keys and `Enter`), with **New session**, **New pane** and **Remove from Flow** under them. You swipe to it and see it in the overview like any other project, also after a restart; **Remove from Flow** takes it out, and it stays in the sidebar; the bar of the island you are in shows the controls you pinned in Classic's header (**Start**, **Open**, **Commit**, the context %; right-click one for **Unpin from header**), and its three-dot menu the rest (**Work**, **Share**, **Popout**, **Voice Call**, **Chat View**, **History** while a web page is in front, **Customize**); the button left of the **X** (`Cmd+Option+Enter`) fills the window with the island, and puts it back; the **X** at the bar's right end closes the island, or the tab in front when it has several (on the islands you are not in, point at the bar to see it), and stays on the right whatever **Close buttons** says; a middle click on a tab closes that tab, and anywhere else on a pane's bar the whole pane with its tabs; a link on a web page that opens a new window opens as a tab in the same pane, right behind that page; a link in a chat opens as a tab in the browser pane that is open in that project already (the page used last when there are several), or in a new pane beside the chat when there is none, and a page of the same site that is open is used again; right-click a web page's tab for **Duplicate**, the same address in a tab right behind; **Open in default browser** (a page that runs on another computer asks for a second click, as in the Browser) and **Annotate** (the pen, `Cmd+Ctrl+A`) on web bars, whose notes wait in a chat of the page's project, and **Run in terminal** reusing free strip terminals; **All panes**, the icon at the top of the rail (under **Flow** where that is on the rail), `Cmd+Option+O` or a pinch opens Overview, every open pane of every project at once, to go to one or drag islands between projects; the icon is lit meanwhile, and a second click, `Esc` or a click on a pane goes back (right-click the icon to unpin or tuck it away; it shows only in Flow); `Cmd+Option+1–9` or vertical two-finger swipe switches projects; swipe sideways with two fingers to move along the strip, as far as you throw it, and it settles where an island is in view; `Option` + swipe/scroll navigates islands (other keys: **Settings > Flow > Moving around**); **Back** and **Forward** go to the island you were in before, in any project, with their hotkeys as in Classic, and as buttons at the top of the sidebar once **Settings > Flow > Power User Flags > Back and forward buttons** is on (at the start of the bar of the island you are in while the sidebar is closed; in a focused web page the hotkeys go back and forward in that page); `Cmd+Option+Return` fills window; `Cmd+Option+M` merges as tab. Drag an island by its bar, or a tab by its name: among an island's tabs it lands where you let go, which also puts an island's own tabs in another order, the middle of another island joins it as a tab, an edge puts it there, a tab dragged out becomes its own island, and Escape or letting go outside the window puts it back. A session dragged from the sidebar lands in the same places (one of another project opens in its own strip instead), also in the overview, where letting go opens it; on a message box it adds a link to that session. Right-click a Space > **Accounts and connectors** to scope Claude/Codex accounts, Connectors, and Browser sign-ins per Space (applies in Classic too while Flow is on).
- **Two X on Windows and Linux**: the X inside a pane closes that pane; the X in the window's own corner, outside the pane, closes Ghostex. While a pane is in view the window's X asks first: **Close pane** (also `Enter`), **Close window** or **Cancel**, with **Don't ask again**. **Settings > Flow > Ask before closing the window** turns the question on and off. `Alt+F4` and the taskbar close at once. Closing the window ends no chat: the server keeps them running, and the panes are back at the next start.
- **Keys on Windows and Linux**: `Ctrl+Alt+arrows` go to the pane on that side and `Ctrl+Alt+Shift+arrows` move the pane (GNOME and some other desktops keep these for their own workspaces: pick other keys for the first in **Settings > Hotkeys**, and drag a pane by its bar to move it), `Alt+Shift+O` opens Overview, `Ctrl+Alt+Shift+1–9` go to a project, `Ctrl+Alt+Enter` fills the window, `Ctrl+Alt+M` merges as tab, `Ctrl+Alt+B` opens an empty pane, `Alt+Shift+A` annotates. With a mouse: `Alt` + wheel goes from project to project, `Shift` + wheel on a pane's bar or `Alt+Shift` + wheel anywhere goes along the strip.
- **CLI & settings**: `ghostex lanes --help`. Settings: `islandsEnabled`, `flowSwipeKeys`, `flowSidewaysWheelKeys`, `flowAskBeforeWindowClose`, `flowBackForwardButtons`. `ghostex settings set islandsEnabled true` leaves the open window in Classic until **Flow** on the rail is clicked; `false` brings it back to Classic at once.
- **Gotchas**: Space account/connector scoping applies only while Flow is enabled.

---

## Gx Air (beta, off by default)

A much simpler outside for the same Ghostex window: your projects with their coordinators on the left and one chat on the right. **Gx Max** is the name of the full window next to it.

- **Open / enable**: **Beta, off by default**. Enable in **Settings > Extensions > Beta > Gx Air** (`gxAirEnabled`), then pick **Switch to Gx Air** in the sidebar's ☰ menu. **Settings and more > Switch to Gx Max** at the bottom of Gx Air's sidebar goes back.
- **Key capabilities**: Switch at any time: the chat that is open, its draft, its scroll place and running work stay, and floating windows close. Click a project to talk to its coordinator, or its arrow for its other coordinators and its sessions; a pink dot means it asks you something, a blue dot that something is new. Projects without a message from you for 3 days (you can change how long) move under **Archived** by themselves and come back when you write to one. The Inbox, Live pages, questions and approvals are the same as in Gx Max. Ghostex opens in the one you used last.
  - **First start**: with no project yet, Gx Air asks what you would like to do first. Pick an idea or write it in your own words, and it makes the project and its coordinator starts on it. Without an AI on this computer it first asks which ones you use, then installs and signs in to them; **I already use Gx on another computer** connects to that one instead.
  - **New project**: the **+** at the top of the sidebar. Give it a name, a color for its ghost and an icon. Its folder is made in your projects folder and it starts with a coordinator; **Use a folder you have** adds one that is there. Change them later with a right-click on the project > **Edit Project**.
  - **Search**: the magnifying glass or `Cmd/Ctrl+K` finds projects, chats and Live pages by name, on every connected computer.
  - **Details**: click the chat's name at the top. It has what stands around the message box in Gx Max (Autopilot, helpers, tasks, the model, Boost, More actions), the messages you sent, and the chat's Live pages. The message box itself has only a **+** for a photo or file, dictation and Send.
  - **Live pages**: they open in the floating window or beside the chat. The button next to the **X** moves a page between the two, and the edge between the chat and the page can be dragged.
- **Its settings**: **Settings and more > Settings** opens five short pages, which change the very same settings as Gx Max. **General**: look, language, notifications, sounds, voice, opening at login, asking before anything big, when quiet projects go under Archived, whether the ghost or the icon is big, and where Live pages open. **Accounts**: what is left of each plan, adding one, and going on with the next account when one runs out. **Computers**: your computers, adding one, and the main computer. **Cloud boxes**: connect Instabox, Agent 37 or Boat, the most a day may cost, and the accounts a box may use. **Phone**: connect or remove a phone. **Switch to Gx Max** there leads to every other setting.
- **On the phone**: its own switch, whatever the computer shows. Turn on **Gx Air (beta)** in the phone's **Settings > General**, then pick **Switch to Gx Air** in the ☰ menu; the gear at the top has **Switch to Gx Max**. The projects of all connected computers are in one list, a tap on a chat's name opens its details, and long presses open the same menus as before. The last line under a project shows while Gx Air is on at its computer.
- **CLI & settings**: On Gx Air's card in **Settings > Extensions > Beta**, while it is on, and under General in its own settings: `gxAirShowBig` (whether a project's ghost or its icon is the big one), `gxAirOpenPages` (`popup` or `beside`) and `gxAirArchiveAfter` (days without a message from you before a project goes under Archived: `1`, `3`, `7`, `14`, `30` or `never`). The switch itself is `gxAirEnabled`. Every other setting is shared with Gx Max.
- **Gotchas**: Gx Air has no built-in browser, terminal panel, Git or view tabs: links open in your default browser, and the rest is one switch away in Gx Max, where it is as you left it. A page opens in the floating window when there is no room beside the chat. There is no Gx Air in the browser version.

---

## Updates (Settings > Updates)

Unified updater for Ghostex, remote computers' Ghostex, enabled agent CLIs, Claude/Codex Swap, Cua Driver, SpaceO, installed tools, Hex, extensions, `code-server`, CEF runtime, and the Easy Connect helper.

- **Open / enable**: **Settings > Updates** (`ghostex settings open --tab updates`) or the header down-arrow update button.
- **Key capabilities**: Per-category check intervals (`updatesCheckGhostex|Agents|Tools|Extensions`), **Download proxy** (`downloadProxy`, `downloadProxyUrl`), **Machine picker** + **Update all machines**, **Not installed** one-click installer list, **Update all** (restarts updated agents into the same chat once idle; Ghostex updates last without stopping agents), per-card **Auto-update** (off by default), and Linux package-manager agent updates (`pacman`/`apt`/`dnf`, plus **Switch, no more passwords** / `ghostex agent-cli switch-install <agent>`).
- **CLI & settings**: `ghostex app-update status|check|install|auto|restart`, `ghostex agent-cli update|switch-install <agent>`. Settings: `updatesCheck*`, `downloadProxy`, `downloadProxyUrl`.
- **Gotchas**:
  - Disabled agents and Hex are never auto-updated or installed by **Update all**.
  - On Linux, system-package agents have no Auto-update switch until switched to the home-folder installer.

### Go back to the version you had

Ghostex keeps the previous version on self-updates so **Settings > Updates > Go back** reverts cleanly without losing chats, projects, or settings (also offered automatically if a new version crashes twice on day one). Releases with irreversible data changes do not offer Go back; deb/rpm installs show the exact downgrade command.

---

## Agents in the terminal (Settings > General)

**How often do you use agents in the terminal?** decides whether Ghostex shows agents that run in a terminal. The first setup asks it under **Pick your agents**.

- **Open / enable**: **Settings > General** (`ghostex settings open --tab experience`).
- **Key capabilities**: **Daily** shows everything about them: the agents that only run in a terminal (Copilot, Droid, Amp, Rovo Dev, CodeBuddy, Qoder, Kimi, OpenClaude, Command Code, Devin, Mastra, ZCode, Freebuff, Empryo, DeepSeek Harness), **Switch to Terminal-based** in a chat, and their settings (**Agents in the terminal** in **Settings > Agents**, **In the terminal** on an agent's page). **Rarely** and **Sometimes** hide all of that and every chat is a native chat; we recommend chat, because Coordinators, the Inbox and Live pages work much better there. New chats start as chats with every answer. After you pick Rarely or Sometimes, each chat that still runs in a terminal moves to chat by itself once it is idle: it keeps its whole conversation and any text you had not sent, and a line in the chat shows where it moved. Picking Daily later leaves those chats as chats.
- **On the phone**: the phone follows each computer's own answer: with Rarely or Sometimes, that computer's native chats have no Terminal View, and its agents have no **Runs as** row (native chats on the phone never show Switch to Terminal-based). Answer it for a computer in the phone's **Settings > Computer > Agents**. The chat box's context ring, Calm Quiet View and Queue while working are in the phone's **Settings > This phone > Chat**; project icons, agent icons and last active times in **Settings > This phone > Sessions**.
- **CLI & settings**: `agentsInTerminal` (`rarely`, `sometimes`, `daily`).
- **Gotchas**: A search for a hidden setting says that Daily brings it back; hidden settings keep their value but do nothing meanwhile. Terminals themselves always stay: New Terminal, the Commands panel, the Terminal view, Actions and Run in terminal. Someone who updated and had no agent in a terminal was set to Rarely, with a notice at the bottom of the sidebar. The levels Chill, Regular and Advanced are gone; what they set are ordinary settings now, and everyone keeps the values they had.

---

## Language (Settings > General > Language)

Translates Ghostex's UI into 11 languages: English (`en`, built in), Indonesian (`id`), Russian (`ru`), Simplified Chinese (`zh-CN`), Japanese (`ja`), French (`fr`), German (`de`), Brazilian Portuguese (`pt-BR`), Spanish (`es`), Polish (`pl`), and Turkish (`tr`).

- **Open / enable**: **Settings > General > Language** (phone: **Settings > This phone > General > Language**). Downloads ~150–200 KB signed language pack on demand.
- **CLI & settings**: `ghostex settings set language <code>`.
- **Gotchas**: Chats, agent replies, and project/file names are never translated; Settings search still matches English terms. Behind a proxy, set **Download proxy** in **Settings > Updates** (and `ghostex server restart` if you changed `HTTPS_PROXY`/`NO_PROXY`).

---

## Appearance and app

Themes, dual Dark/Light setups, artwork, window transparency, animated backgrounds, fonts, zoom/scaling, Broadcast Mode, power/sleep, windowless web views, and Debugging.

- **Open / enable**: **Settings > Interface** group: **Themes** (`--tab theme`; the last row of its **Power User Flags**, **Pop-ups stay for** (`popUpSeconds`, 8 by default), sets how many seconds pop-up messages stay), **Sidebar**, **Sessions**, and **Broadcast Mode** (`--tab broadcastMode`). The app font, **Scale**, **More size options** and what happens when your computer starts are on **Settings > General** (`--tab experience`), with scrollbars, the pane outline, panel animations, text strength and the sidebar width in its **Power User Flags**; these were the Text & Fonts, Size & Zoom and Window & Layout pages, and their old links open General. Also **Settings > Power & Sleep**, **Settings > About** (Reset all settings to defaults), and **Settings > Extensions > Debugging** (`--tab debugging`).
- **Key capabilities**:
  - **Dual Dark/Light setups & Themes**: Separate Dark and Light setups (**Ghostex uses**: Dark / Light / Auto). Built-in **Default**, 9 Dark Art themes, 4 Light Art themes, 4 Agent-made looks, **Community themes** (Catppuccin, Tokyo Night, Solarized, Nord… loaded from GitHub; share yours via **Submit to Community themes…**), **Your themes** (synced via `savedThemes`), **Floating Editor** (the button at the top of Themes, or **Theme** in the left rail's `⋯`: a small window over the app with every theme setting of this page, **Undo**, and **Reset to <theme>** for the theme's own values), and **Design a theme** with Ghostex AI (`ghostex chief design-theme`).
  - **Artwork, Transparency & Fine-tune colours**: Per-setup Artwork (None, theme art, **Your image…**, **Animated** shaders or Your video) with Picture/ASCII/Dither styles, Dimming, and Blur. Window glass transparency (Fully transparent or Wallpaper) pauses while artwork is shown. **Fine-tune colours** (Power User Flag) customizes borders, text, accent, bubbles, and status colors with readability warnings; any agent can restyle via `ghostex theme` with 20-step undo/redo.
  - **Fonts & Scale**: One **App font** (`sessionChatFontFamily`) plus one **Monospace font** (`terminalFontFamily`, for terminals and code, set in **Settings > Terminal**); themes never change fonts. **Scale** (`interfaceScalePercent`, `Cmd+`/`-`/`0`) scales the whole app together (menus, dialogs, panels and headers included; web pages keep their own zoom) unless **Scale areas separately** (`interfaceScaleAreasSeparately`) is on. Linux reads desktop display scale automatically (`linuxDisplayScale` overrides).
  - **Draw web pages in the window** (`windowlessWebViews`, **Settings > Browser > Pages**, off by default): Renders web views inside the main window so menus/tooltips float over them (requires restart; auto-disables if graphics acceleration fails).
  - **Debugging** (**Settings > Extensions > Debugging**): Holds **Show debug UI controls** and expiring **Diagnostic logs** areas (15m / 1h / 3d max; errors/crashes always log). Read recent logs from the CLI with `ghostex logs [--file <name>] [--grep <text>]` or collect a diagnostics folder (app state, server health, and logs) with `ghostex bundle`.
- **CLI & settings**: `ghostex theme list|apply|community|background|read|set|save|submit|undo|redo|history`, `ghostex chief design-theme`. Key settings: `sidebarTheme`, `darkThemePreset`, `lightThemePreset`, `windowArt*`, `windowGlass*`, `themeRoles`, `sessionChatFontFamily`, `terminalFontFamily`, `interfaceScalePercent`, `scrollbars`, `closeButtonsOnRight`, `windowlessWebViews`, `debuggingMode`.
- **Gotchas**:
  - On Linux compositors without window blur (GNOME, Hyprland with blur off / Omarchy default), Ghostex keeps transparent windows solid (turn on Omarchy's Glassy Windows for blur; Wallpaper and Animated work without compositor blur).
  - **Reset all settings to defaults** (**Settings > About**) preserves saved remote machines, usage analytics choice, and Accounts privacy toggles.

### Broadcast Mode (Settings > Broadcast Mode)

Hides emails, API keys, tokens, IPs, SSH hosts, pairing codes, account names, and home paths across UI, chats, terminals, Files/Changes, and Live pages while streaming or recording, and covers non-localhost web views.

- **Open / enable**: **Off by default** (syncs across devices). Toggle in **Settings > Broadcast Mode**, Quick Access ("Toggle Broadcast Mode"), tray menu, or `ghostex broadcast on|off|status`. Auto-enables during Remote screen / phone screen recording while `broadcastAutoOn` is on. It also masks private values in the iPhone Live Activity's session, agent and project names, from its next update. **Hide emails** (`hideAccountEmails`) masks account emails even when Broadcast mode is off.
- **Pictures agents show you**: **Agents hide private things in pictures** (`agentsHideInPictures`, same page, **off by default**, syncs). Off: agents put pictures in as they are and spend nothing on checking them. On: they blur or cover names, emails and keys. A running chat hears a change with its next message. While Broadcast mode is on, agents are not told to leave pictures as they are.
- **Gotchas**: Copy still copies real text and agents receive real text (with a note not to print secrets). Cannot redact text inside images, other apps, or plain-word passwords; on iPhone, covers the entire terminal.

### When your computer starts (start at login, resume after a restart)

**Settings > General > When your computer starts**: **Start Ghostex's server when you log in** (`startServerAtLogin`) keeps `gxserver` reachable without opening the app; **Also open the Ghostex app** (`openAppAtLogin`); **Resume sessions after a restart or power loss** (`resumeSessionsAfterRestart`) resumes running agent chats automatically. **Settings > Power & Sleep** has **Always keep this computer awake** (`keepAwakeAlways`, on by default), **Keep the screen from locking** (`keepAwakeScreenUnlocked`, off by default), and macOS **Prevent lid-close sleep** (for closed-lid Remote screen).

### Memory guard (when the computer runs out of memory)

**Settings > Power & Sleep > Memory** (`memoryGuardEnabled`, on by default): After 10s of critical memory pressure (macOS/Linux), stops the largest child build/test/dev-server of the heaviest agent session (>2 GB), restarts the agent if it is the culprit (a Codex that Native chats share comes back in all of them), or stops the session 30s later with a **Resume** card. Never touches sessions under 2 GB or apps outside Ghostex. On Linux, when memory is gone faster than that, Linux itself ends an agent before your desktop, browser or Ghostex; the chat says **ran out of memory**, and a Native chat starts again where it left off (this order holds even with the setting off). Syncs across all computers. (Not on Windows yet.)

---

## Data folders

On macOS and Linux, Ghostex stores settings, sessions, chat history, pasted images, and logs in `~/.config/ghostex`, `~/.local/state/ghostex`, `~/.local/share/ghostex`, and `~/.cache/ghostex` (or one folder when `GHOSTEX_HOME` is set), locked to owner-only permissions. Local clients verify the listener on `127.0.0.1:58744` belongs to your OS account before sending the auth token.

---

## Disk space and automatic cleanup

Screenshots returned by agent tools are only saved to disk when you open that chat (chats you never open do not save copies, and pictures already saved stay where they are). Once a day (no setting needed), Ghostex cleans old generated files: agent screenshots >60d (keeps `release-*`, `youtube-*`, and user-pasted chat/board images), Live pages >90d (7 days once the agent replaced or withdrew one), idle logs >14d, crash reports & migration backups >30d, cached Codex copies >30d, and idle closed sessions >90d (keeps pinned/favorites and never touches agents' own conversation files).

The card of a deleted Live page no longer waits in the Inbox. Opening it brings up its newer version; if there is none, it says why the page is gone and, while its agent can be reached, has **Ask for it again**.

---

## Storage (what fills each computer's disk)

Visual disk-usage treemap (based on `disktree`, MIT) across all connected computers plus opt-in automatic cleanup of Ghostex worktrees, build output, test copies, and agent temp folders.

- **Open / enable**: Click **Storage** in the rail's `⋯` menu and press **Install**, or install in **Settings > Extensions > Storage** (downloads a small disk scanner for that computer). Once installed, press **Open** there, search **Storage** or "disk space" with Cmd+K, or click its icon on the rail (behind the rail arrow until you keep it in view).
- **Key capabilities**: Interactive folder treemap (Size / Files / Age; computer dropdown at the top): click a folder to go in, right click a folder, file or list row for everything it can do (Open, show it in the file manager on this computer, Copy path, Select, Remove…), Cmd+click (Ctrl+click on Linux and Windows) to select several, Shift+click for a range in the side lists, Esc to clear; the bar at the bottom shows what is selected with **Clear** and **Remove…**. Also a **Ghostex space** breakdown, including **Live pages and recordings** with their size per project (tick a project to delete the pages it no longer needs; pages that wait for you, are starred or are shared with a link stay, and these never go in an automatic cleanup), safe **Review** before deleting or moving to Trash, **Clean up now…** (always previews before removing), and opt-in auto-cleanups (all off by default): **Auto clean worktrees** (saves unsaved work to a hidden git commit first), **Clear build output in idle worktrees**, **Remove leftover test copies**, and **Clear agent temp folders**, plus **Warn when a computer is low on space** (<20 GB, on by default).
- **CLI & settings**: `ghostex open-page storage`, `ghostex cleanup`. Settings: `cleanUpMergedThreads`, `storageWorktreeIdleDays`, `storageClearBuildOutput`, `storageBuildOutputIdleDays`, `storageRemoveTestCopies`, `storageClearAgentTemp`, `storageLowSpaceWarning`.
- **Gotchas**: Every auto-delete switch starts off until you enable it; phone gets low-space alerts only (no Storage page).

---

## Usage analytics

Minimal, anonymous usage telemetry sent only by local `gxserver` to PostHog using a random per-install UUIDv4 (country-only GeoIP, raw IPs discarded; remote SSH servers send 0 events; brand-new installs send 0 bytes until onboarding finishes). Never sends prompts, code, paths, project/session/workspace names, emails, account IDs, custom names, or theme colors.

- **Three states**:
  1. **Default ON**: Anonymous fixed-enum counts, OS/version, and activity-gated daily/weekly rollups.
  2. **Settings switch OFF** (**Settings > About** or onboarding, `analyticsEnabled: false`; preserved across Reset): Stops all usage tracking immediately, wipes details, rotates ID, and sends at most 1 anonymous weekly active count.
  3. **Complete opt-out** (0 events ever): Start Ghostex / `gxserver` with `DO_NOT_TRACK=1`, `GHOSTEX_TELEMETRY_DISABLED=1`, or `--no-analytics` (quit Ghostex first).
- **Inspect**: **Settings > About > View what's sent**, or `GHOSTEX_TELEMETRY_DEBUG=1`.

---

## Sending feedback

File public GitHub bug reports or feedback directly from Ghostex—optionally with an AI agent that gathers redacted logs/settings and reproduces the issue first.

- **Open / enable**: `☰ > Send Bug / Feedback with AI` (phone: `☰ > More > Send Bug / Feedback with AI`), **Feedback or Bug** at the bottom of the sidebar, or Cmd+K (phone: Search) and type what you want: "send bug", "report a bug", "feedback". Requires your GitHub username (remembered) and supports up to 5 screenshots (≤5 MB each).
- **Key capabilities**: **Collect details with AI to help the developer** (on by default) starts a chosen agent in `~/.config/ghostex` (or on the active remote computer), investigates read-only, strips secrets/paths, shows you the draft, and files it only after you confirm. Includes **Copy Report** on "Message not sent" cards, browser fallback if `gxserver` is down, and automatic redacted crash-report prompts (desktop & mobile; iOS keeps the last 5 in **Settings > Devices > Troubleshooting > Crash reports**).
- **CLI & settings**: `ghostex feedback send --title <t> --body-file <f> --github-user <u> [--image <f>] [--attach <f>] [--dry-run]`, `ghostex feedback comment --issue <n> --body-file <f>`, `ghostex feedback brief`.
- **Gotchas**: Reports are public on Ghostex's GitHub—always review the draft before sending.

---

## Library and the Agents folder

Everything your agents make for you, in one folder of your own and on one page.

- **Open / enable**: **Library** in the rail's **⋯** menu (pin it there to keep it on the rail), or `ghostex open-page library`. The folder is **Agents** in your home folder and is made when the first file goes in.
- **What goes in**: pictures, videos, sounds, documents and other finished files an agent shows you in its answer, Live pages (a few minutes after they were shown), what Media Gen made, Ghostex Capture's pictures, and as **Working files** the pictures you paste and the ones agents look at while they test. Each is a copy: the original stays where it is, and old chats and links keep working. Files from before come in by themselves in the background.
- **How it is sorted**: a folder per project, in it **Pictures**, **Films**, **Sounds**, **Documents**, **Live pages**, **Other files** and **Working files**. Chats without a project have **No project**. A name that is taken gets a number; nothing is overwritten, and Ghostex never deletes from the folder by itself.
- **What stays out**: code, settings, keys, passwords and sign-ins, hidden folders. A project's own documents stay in the project; the Library lists them where they are.
- **On the page**: **Thumbnails** or **Details**, grouped by day, project or type, sorted by date, name or size, with filters for type and project (type to find one; the ones you worked in last come first) and a search for names, chats and prompts. It remembers the view, the grouping and the sorting. Click a file to open it; right-click for **Go to its chat**, **Rename**, **Download**, its path, its folder and **Delete** (to the Trash). A file that isn't in the Agents folder, such as a project's own document, has **Remove from list** instead: the file stays, the notice has **Undo**, and the type **Removed from list** shows what was removed, with **Put back in list**. **All types** leaves Working files out; pick **Working files** to see them.
- **Media Gen in it**: the **Media Gen** button on the page shows what Media Gen made, with the box to make more.
- **Other computers**: each computer has its own Agents folder; the page lists the files of every connected one.
- **Another folder**: **Settings > Projects > For every project > Files from agents go in** (`agentsFolder`, per computer; only you can change it, an agent can't). New files go to the new folder; the ones you have stay where they are and stay in the Library.
- **Gotchas**: On Linux with Btrfs or XFS and on a Mac a copy takes no extra room; on other disks it takes as much as the file. When the disk gets full, files are listed where they are and copied once there is room. Rename a file on the page and its chat still shows it, because the chat has the original; only a file the agent wrote straight into the Agents folder can't be shown in its chat after that, and the page says so first.

---

## Media Gen (images, image edits, video, and sound)

Unified image generation, image editing, video generation, and sound (a voice reading a text, sound effects, music) for you and every coding agent, backed by your own APIs (**OpenRouter**, **Google AI Studio / Gemini**, **fal.ai**) or included plans (**Antigravity** Nano Banana, **Codex** GPT Image and its Sound plugin).

- **Open / enable**: Click **Media Gen** on the left rail (behind the rail arrow if tucked) for the gallery & quick generator (the **Library** with Media Gen's things shown), or open **Settings > Media Gen**. Someone who has set nothing up sees what to start with there: **Use a plan you already have** (**Codex** or **Antigravity**, costs nothing extra, makes no video), **Or pay per picture, video or sound** (**Add Key…** for **OpenRouter**, **fal.ai** or **Google AI Studio**).
- **What it costs**: **Today** shows what was spent, by which service, and the limit for a day ($5 at first). **Ask me before a picture, video or sound costs more than** is $0.25 at first. Above that, or once the day's limit is reached, the agent asks the user on a card in the chat first; the day ends at midnight. Plans never count. What the user makes themselves in Media Gen is never stopped.
- **Which model makes it**: For **Pictures**, **Edits**, **Videos** and **Sounds** the model that comes **First** and the one **If that fails**, each with its price; any other model can be typed as `provider:model`. Videos can say **Ask me each time**. A paid second model that steps in is held to the same limits, and a card in the chat says what it cost. When Ghostex doesn't know its price, the user is always asked. Autopilot never answers Media Gen's cards.
- **Make one yourself**: Write in the box at the bottom of **Media Gen**. The tabs at the top (**All**, **Image**, **Edit**, **Video**, **Audio**) choose both what you see and what you make. In the box are the model, the shape and how many (up to 4), a video's length and sharpness, or a sound's kind, voice and length. The button shows the price before you press it. The model's menu lists name, service and price, and its search takes any `provider:model`; its last lines change the model that steps in (**If it fails**) and keep the picked one (**Always start with …**). **Edit** and **Video** start from a picture of the gallery or a file.
- **Sounds**: **Audio** makes a voice that reads a text, a sound effect or music, and offers only what a model can make: its own voices (with a short sample where there is one), languages, longest text and lengths, with the price before the start. ElevenLabs works with the OpenRouter or fal.ai key, no key of its own. Every sound plays right in Media Gen.
- **In your plans** / **Pay per picture, video or sound**: a switch for each plan (or **Sign In…** when it is signed out), and for each service its key (**Add Key…**, or **Change Key…** and **Remove Key…** in its `⋯`), what it cost this month, and what a picture and 5 seconds of video cost. A key can also be a 1Password address (`op://`).
- **Where everything is kept**: keys, models, limits and pictures are on one **Computer**; the other computers and the phone use them from there. **Folder** says where new pictures, videos and sounds go. When that computer is off, the page says so and lets the user pick another one.
- **CLI & settings**: `ghostex media image|edit|video|audio|models|status|history|defaults|guide`.
- **Gotchas**: Codex makes sounds of up to 180 seconds and sometimes can't save them (a known Codex fault, openai/codex#70471); Ghostex then says so. Real people's voices can't be copied. Sound needs this version on the computer with the keys too. Keys, plans and models are set on the computer (the phone has the gallery, the box to make one, and the two limits).

---

## Answering the common questions

- **"Generate images, video, a voice, sound effects or music from an agent"**: Set up a plan or a key in **Settings > Media Gen**, open **Media Gen** on the rail, or run `ghostex media image|edit|video|audio` (`ghostex media guide`).
- **"Where are the files my agents made?"**: In **Agents** in your home folder, sorted by project, and in the app under **Library** (`ghostex open-page library`).
- **"Make Claude control Codex"**: See **Agents, actions, and orchestration** (`ghostex agents guide`).
- **"Match the terminal width to the chat"**: `ghostex settings set terminalViewWidthMode match-chat`.
- **"How do I annotate a Browser page or Markdown file"**: Browser pages and HTML files in Files use **Agentation** (`Cmd+Ctrl+A` / `Alt+Shift+A` or **Annotate** in the header); Markdown files in Files support selecting text to comment or mark Looks good / Clarify / Needs tests and sending to the last-clicked session.
- **"Update everything" / "update my agents"**: **Settings > Updates > Update all** (`ghostex settings open --tab updates`), or `ghostex agent-cli update <agent-id>` for one CLI.
- **"Use Ghostex from my phone or another computer"**: See **Remote machines, web, and mobile**, then `ghostex settings open --tab remote`.
- **"Have my coordinator run work on my other computer"**: Connect that computer (**Settings > Devices**, with **Agents can use it** on), then tell the coordinator `"run this on <computer name>"` (or `ghostex coordinator start-thread --computer <name>`).
- **"Run an agent on a schedule"**: Open the **Automate** view (switch: **Settings > Extensions > Views**) or drive `ghostex automation-save` (`ghostex automations --help`).
- **"Play a sound and notify me when an agent finishes"**: Set `completionSound` (not `off`), optional `needsYouSound`, `notificationSoundVolume` (0–100, default 30), `showMacOSAttentionNotifications true`, and optional sidebar bell (`notificationsTitlebarButtonHidden false`).
- **"What does the Beads view do, and how do I start work on a bead?"** (also "Kanban board"): Enable **Beads** (**Settings > Extensions > Views**); click **Send to coordinator** or **Start new session** on a card, or run `ghostex board start-work <bead-id> [--coordinator --project-id <id>]`.
- **"Does a coordinator use the Kanban board?"**: Not automatically. A coordinator tracks its own **Work panel** items (`W<n>`); tell it `"use Beads to manage the work"` (it reads `ghostex board guide`) or send a card from Beads with **Send to coordinator**. Docs: `ghostex.dev/docs/workflows/coordinators`.
