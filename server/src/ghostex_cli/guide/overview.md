# Ghostex overview

Ghostex is a desktop workspace for running AI coding agents (Claude Code, Codex,
Grok Build, OpenCode, Pi, Antigravity, and other agent CLIs) side by side across many
projects. Every agent runs in a persistent session that keeps going when the window
closes, as a native chat or in its own terminal; Ghostex adds
the sidebar, the chat view, the browser, the editor, the board, and the
automation and remote-access layers around those sessions.

Run `ghostex guide <chapter>` for the details:

features Views, sidebar, sessions, chat, agents and orchestration, coordinators, browser,
editor, board, docs, automations, remote and mobile, notifications
settings Every setting with its key, type, allowed values, default, and
the page it lives on (use with `ghostex settings`)
hotkeys Every shortcut and its default binding
connectors Connecting Slack, Google, GitHub and other apps

## The window

- **Work area header**: the window has no separate title bar. The first row of
  the work area shows Back/Forward, and the project icon, project
  name and current session title as one breadcrumb. On the right are the
  **Start**, **Open** and **Commit** buttons in one outline (Quick Actions, Open In and Git
  actions, each with an arrow for its menu; Start and Open show only while the
  Actions and Open In extensions are on, and Actions is off by default), the chat's
  **Work** button and **Session Details** button (the context ring), a **⋯** button, and the command terminal and view
  panel toggles. The ⋯ menu holds the header's other controls, in groups split by a
  line (this chat's Share, Popout, and Work or Session Details once unpinned; the project's;
  Voice Call; the panels), each row saying what it is doing now
  (Open, Live, In a call), and ends with **Customize**, which opens
  Settings > Extensions on Panels & menus, where Header buttons such as Git actions are
  turned on or off (Voice agent is under Built-in). Claude and Grok Bot are buttons on the
  rail, once their extensions are on. Point at a row and click
  its pin to put that control back in the header. Right-click a control in the header
  to unpin it into ⋯ (for Start, Open, Commit and the Voice headset, Unpin from header
  is the last row of the menu the right-click opens). Every control can be pinned or
  unpinned, the choice stays on this computer, and a control in use (a voice
  call open, the chat shared) stays in the header until you turn it
  off. The header covers your sessions only: when a view panel
  is open, the panel's own tabs take the rest of that same row, so the tabs sit
  over the view and the header's buttons over your sessions. Narrow the Agents
  Panel and the buttons drop their labels and the breadcrumb drops the project
  name. There is no line under the header: your chat fades out beneath it. Drag
  the header, or the sidebar's top row, to move the window.
  On Windows, and on Linux where the desktop draws no title bar (Hyprland and
  Omarchy), the window's minimize, maximize and close buttons sit at the right
  end of that row. On Omarchy, minimize shows only while the window is on a
  floating workspace, and sends the window to the dock.
- **Sidebar** (left by default): projects, their sessions, tags and filters
  (every connected computer's projects in one list, a project on several
  computers as one entry, unless Computers is set to A tab each), and the sidebar menu under the three-lines button (☰) at
  the top right (Sort & Filter, Collapse All, then under a New heading Terminal, Coordinator and Browser, then
  Connect a Phone, Connect a Computer, Import Chats..., Keep Awake (macOS), then Join Discord and Send Bug / Feedback with AI, then the Ghostex submenu and
  Settings; Commands, Agents Hub, All Automations, Ask Ghostex AI, Extensions, Dev servers and Resources are the
  rail's (pinned or under its ⋯); Ghostex holds New Window, Check for Updates, Restart Ghostex, Quit
  Ghostex, and Quit Ghostex & BG Service, which also stops the background
  service and every session). The
  sidebar's top row holds Add project, the Notifications bell (off by
  default, Settings > Extensions) and that menu button. Under it, the New session button (Cmd+N) starts a one-click chat
  draft with a setup bar above the message box to pick the project, folder,
  branch, or the No project and Coordinator toggle pills; the agent and model
  are picked from the model pill at the bottom left (Option+P, or Option+A). **Inbox** under it lists what
  waits for you in every project, with a count. The bottom of the sidebar holds your
  account usage meters, which are the last thing in it; the usage switch at the
  rail's foot pins and unpins them (point at it to peek), and a right-click on
  them offers Hide all usage meters. There are no other buttons down there:
  Settings is a row of the sidebar menu and a gear at the rail's foot, and Commands is on the rail's ⋯
  menu, with Cmd+, and Cmd+Shift+P as their hotkeys.
- **Work area**: your sessions, and the views open beside them. The sessions are
  a grid of panes and tabs; a pane shows a chat or a terminal, and a Terminal-based
  agent session can show either one for the same conversation. Opening VS Code, Browser,
  Beads, Automate or Files puts it in a panel on the right with a divider you can
  drag, and your agents keep running on the left. VS Code, Beads and Automate are off on new
  installs: turn them on in Settings > Extensions. The panel's tab strip shares
  the header's row: several views can be open at once, the **+** opens another,
  and the buttons at its end expand the panel over the Agents Panel or pop it out
  into its own window. With nothing open it shows **Open a view**, a picker of
  everything this project can open. Project views load on demand and sleep when unused.
  The view panel toggle at the right end of the header, or Cmd+Option+B, opens
  and closes the whole panel.
- **More windows**: File > New Window (Cmd+Shift+N) opens another full window
  on the same projects and sessions, for a second monitor or Space; each window
  keeps its own sidebar selection, panes and views, and every open window comes
  back at the next launch.
- **Search** (Cmd+K, or Ctrl+K on Windows and Linux; also called Quick Access):
  finds chats and what was said in them, projects, files, Inbox items, commands,
  settings and saved prompts in one box. Cmd+P opens it on Chats, Cmd+Shift+P on
  Commands.
- **Settings** (Cmd+,): a narrow icon rail on the left with a page list beside it for the
  selected group. **Updates** (with how many updates count) and **Experience** sit on the rail by
  themselves at the top, **Accounts** by itself right below Agents, and **About** by itself at the
  bottom; each opens its page with no list beside it. The groups are **Interface** (Themes, Text &
  Fonts, Size & Zoom, Window & Layout, Sidebar, Sessions, Broadcast Mode), **Working** (Chat, Chat Box, Chat Transcript, Boosts, Terminal,
  Files & Links, Browser, Browser Profiles, Projects), **Input** (Hotkeys, Dictation, Voice Agent), **Agents** (Agents,
  Background model, Media Gen, Coordinators, Agent Permissions, Autopilot, Secrets, Integrations, Browser Use, Computer Use, Grok Bot), **Devices** (Overview, Pairing & access,
  Saved computers, This computer, Tailscale, Remote screen, Advanced), **Connect** / **Connections** (Sync,
  Shared Chats, Share Links), **System** (macOS Permissions on a Mac, Notifications, Power & Sleep) and **Extensions** (the
  Extensions catalog first, followed by each enabled extension's page: Workspaces, Cloud Boxes,
  Connectors, Actions, Open In, Beads, Storage, Grok Bot Embed, Freefall, Default Apps and
  Debugging while each is turned on). A
  group icon shows only while at least one of its pages does, and one search box finds rows on
  every page. Every page starts with its title and a one-line intro saying what the page is for.
  Settings is a window of its own: drag it by its top edge anywhere, onto another screen too,
  and it opens where you left it next time. It stays open while you work in Ghostex or another
  app, and closes only with its round × or Escape.
- **Dialogs** such as Quick Access and Add Project open
  over the middle of the window. Quick Access, the Agents Hub and
  Rename close when you click somewhere else; most others, such as Add Project, stay open. Close
  one with Escape or the round × in its top corner (left on macOS, right on Windows and
  Linux), which appears while the pointer is near the top of the dialog.

## Key concepts

- **Project**: a folder (or git worktree) in the sidebar. Projects can be
  grouped, reordered, and given per-project agents, actions, and defaults.
- **Session**: one chat or terminal, usually running one agent conversation.
  Sessions persist across app restarts (the terminal host keeps the process alive), can be
  slept to free RAM and woken later, pinned, tagged, renamed, forked, and
  resumed from history.
- **Session Chat**: the GUI rendering of an agent session, with a composer,
  prompt queue, transcript, tool cards, and image paste. A Terminal-based session
  toggles between chat and terminal with one click or hotkey; a Native chat has no
  terminal view. Agents can draw
  **Ghostex visuals** (gx visuals: charts, stat tiles and tables), ask in a
  **Ghostex form** (gx form: questions with choices) and show a **Live
  page** (an HTML page such as a mockup, once called a Ghostex page or gx
  page) right in the chat.
- **Agents**: the configured agent buttons per project (built-in CLIs plus
  custom commands), Global Actions, and the Agents Hub (the skills, instructions and
  hooks every agent reads).
- **Coordinator**: an agent session you talk to that hands the work to
  threads (agent sessions it starts, shown indented under it in the sidebar)
  and reports back when they finish or need you. Start one by turning on the
  Coordinator toggle pill in a new chat's setup bar, or choose Coordinator in a
  project header's chat menu or the sidebar main menu (☰).
- **Extensions**: optional views and panels (VS Code, Browser, Beads, Automate,
  Files, and third-party ones) installed from Settings > Extensions.
- **gxserver**: the local daemon that owns sessions, projects, settings sync,
  automations, and the HTTP API the `ghostex` CLI, the web app, and the mobile
  app talk to. A remote machine runs its own gxserver; the desktop app connects
  to it over SSH or Easy Connect.

## The `ghostex` CLI

`ghostex` (alias `gx`) is installed with the app. Agents use it to list and
control sessions, create agent sessions and send them prompts, read output,
manage automations and the board, search prompt history, and now to read this
guide and change settings. `ghostex --help` is the command catalog
(`ghostex <command> --help` for one command), and `ghostex agent-guide` tells
an agent what it can do in Ghostex and which guide to read.
