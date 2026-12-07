# Ghostex overview

Ghostex is a desktop workspace for running AI coding agents (Claude Code, Codex,
Cursor, OpenCode, Pi, Antigravity, and other agent CLIs) side by side across many
projects. Every agent runs in a real, persistent terminal session; Ghostex adds
the sidebar, the chat view, the browser, the editor, the board, and the
automation and remote-access layers around those sessions.

Run `ghostex guide <chapter>` for the details:

features Views, sidebar, sessions, chat, agents and orchestration, coordinators, browser,
editor, board, docs, automations, remote and mobile, notifications
settings Every setting with its key, type, allowed values, default, and
the page it lives on (use with `ghostex settings`)
hotkeys Every shortcut and its default binding

## The window

- **Work area header**: the window has no separate title bar. The first row of
  the work area shows Hide sidebar, Back/Forward, and the project icon, project
  name and current session title as one breadcrumb. On the right are the
  **Start**, **Open** and **Commit** buttons in one outline (Quick Actions, Open In and Git
  actions, each with an arrow for its menu; Start and Open show only while the
  Actions and Open In extensions are on, and Actions is off by default), the chat's
  **Work** button and **Session Details** button (the context ring), a **⋯** button, and the command terminal and view
  panel toggles. The ⋯ menu holds the header's other controls, in groups split by a
  line (this chat's Share, Popout, and Work or Session Details once unpinned; the project's;
  Claude, Grok Bot and Voice Call; the panels), each row saying what it is doing now
  (On, Live, In a call), and ends with **Customize header buttons**, which opens
  Settings > Extensions on Panels & menus, where Header buttons such as Git actions are
  turned on or off (Claude, Grok Bot Embed and Voice agent are under Built-in). Point at a row and click
  its pin to put that control back in the header. Right-click a control in the header
  to unpin it into ⋯ (for Start, Open, Commit and the Voice headset, Unpin from header
  is the last row of the menu the right-click opens). Every control can be pinned or
  unpinned, the choice stays on this computer, and a control in use (Claude or Grok
  Bot on, a voice call open, the chat shared) stays in the header until you turn it
  off. The header covers your sessions only: when a view panel
  is open, the panel's own tabs take the rest of that same row, so the tabs sit
  over the view and the header's buttons over your sessions. Narrow the Agents
  Panel and the buttons drop their labels and the breadcrumb drops the project
  name. There is no line under the header: your chat fades out beneath it. Drag
  the header, or the sidebar's Search row, to move the window.
  On Windows, and on Linux where the desktop draws no title bar (Hyprland and
  Omarchy), the window's minimize, maximize and close buttons sit at the right
  end of that row. On Omarchy, minimize shows only while the window is on a
  floating workspace, and sends the window to the dock.
- **Sidebar** (left by default): projects, their sessions, tags and filters
  (every connected computer's projects in one list, a project on several
  computers as one entry, unless Computers is set to A tab each), and the More Options menu under the three-lines button (☰) at
  the top right (Sort & Filter, Collapse All, then under a New heading Terminal, Coordinator and Browser, then
  Connect a Phone, Connect a Computer, Keep Awake, then Join Discord and Send Bug / Feedback, then the Tools and Ghostex submenus and
  Settings; with the rail on, Commands, Agents Hub, All Automations and Ask Ghostex AI are the
  rail's (pinned or under its ⋯), and with the Classic sidebar the menu lists them too; Ghostex holds New Window, Check for Updates, Restart Ghostex, Quit
  Ghostex, and Quit Ghostex & BG Service, which also stops the background
  service and every session; Tools holds Import
  Sessions, Extensions, Dev servers and Resources). The
  sidebar's top row holds Search, Add project, the Notifications bell (off by
  default, Settings > Extensions) and that menu button. Under it, the New session button (Cmd+N) starts a one-click chat
  draft with a setup bar above the message box to pick the project, folder,
  branch, or the No project and Coordinator toggle pills; the agent and model
  are picked from the model pill at the bottom left (Option+P, or Option+A). The bottom of the sidebar holds your
  account usage meters, which are the last thing in it; point at them for the
  small button that hides them. While they are hidden, the usage icon shows at
  the bottom right when the pointer is at the bottom of the sidebar (point at
  it to peek, click it to pin them). The workspace button (when Workspaces is on) sits on a
  line of its own above the meters, at the left. There are no other buttons
  down there: Settings is a row of the More Options menu and Commands is on the
  rail's ⋯ menu (a row of More Options with the Classic sidebar), with
  Cmd+, and Cmd+Shift+P as their hotkeys. Search is an icon button that keeps
  its name and shortcut in its tooltip.
- **Work area**: your sessions, and the views open beside them. The sessions are
  a grid of terminal panes and tabs; each pane can show the raw terminal or the
  Session Chat rendering of the same agent conversation. Opening Code, Browser,
  Beads, Automate or Files puts it in a panel on the right with a divider you can
  drag, and your agents keep running on the left. The panel's tab strip shares
  the header's row: several views can be open at once, the **+** opens another,
  and the two buttons at its end pop the view out into its own window or expand
  it over the Agents Panel. With nothing open it shows **Open a view**, a picker of
  everything this project can open. Project views load on demand and sleep when unused.
  The view panel toggle at the right end of the header, or Cmd+Option+B, opens
  and closes the whole panel.
- **More windows**: File > New Window (Cmd+Shift+N) opens another full window
  on the same projects and sessions, for a second monitor or Space; each window
  keeps its own sidebar selection, panes and views, and every open window comes
  back at the next launch.
- **Quick Access** (Cmd+Shift+P): search every command, pane action, settings
  shortcut, and recent session. Cmd+P opens it on Recent Sessions.
- **Settings** (Cmd+,): a narrow icon rail on the left with a page list beside it for the
  selected group. **Updates** (with how many updates count) and **Experience** sit on the rail by
  themselves at the top, and **About** by itself at the bottom; each opens its page with no list
  beside it. The groups are **Interface** (Themes, Text & Fonts, Size & Zoom, Window & Layout),
  **Working** (Chat, Boosts, Sidebar, Sidebar & Sessions, Terminal, Files & Links, Browser, Projects),
  **Input** (Hotkeys, Dictation, Voice Agent), **Agents** / **Agents & accounts** (Agents, Accounts,
  Coordinators, Permissions, Autopilot, Secrets, Integrations, Grok Bot), **Connect** / **Connections** (Remote, Sync,
  Collab, Sharing), **System** (Notifications, Power & Sleep, Security) and **Extensions** (the
  Extensions catalog first, followed by each enabled extension's page: Workspaces, Cloud Boxes,
  Connectors, Actions, Open In, Beads, OS Integration and Debugging while each is turned on). A
  group icon shows only while at least one of its pages does, and one search box finds rows on
  every page. Every page starts with its title and a one-line intro saying what the page is for.
  Settings is a window of its own: drag it by its top edge anywhere, onto another screen too,
  and it opens where you left it next time. It stays open while you work in Ghostex or another
  app, and closes only with its round × or Escape.
- **Dialogs** such as Quick Access and Add Project open
  over the middle of the window and stay open when you click somewhere else. Close
  one with Escape or the round × in its top-right corner, which appears while the
  pointer is over the dialog.

## Key concepts

- **Project**: a folder (or git worktree) in the sidebar. Projects can be
  grouped, reordered, and given per-project agents, actions, and defaults.
- **Session**: one terminal pane, usually running one agent conversation.
  Sessions persist across app restarts (the terminal host keeps the process alive), can be
  slept to free RAM and woken later, pinned, tagged, renamed, forked, and
  resumed from history.
- **Session Chat**: the GUI rendering of an agent session, with a composer,
  prompt queue, transcript, tool cards, and image paste. Toggle between chat and
  terminal for the same session with one click or hotkey. Agents can draw
  **Ghostex visuals** (gx visuals: charts, stat tiles and tables), ask in a
  **Ghostex form** (gx form: questions with choices) and show a **Live
  page** (an HTML page such as a mockup, once called a Ghostex page or gx
  page) right in the chat.
- **Agents**: the configured agent buttons per project (built-in CLIs plus
  custom commands), Global Actions, and the Agents Hub catalog.
- **Coordinator**: an agent session you talk to that hands the work to
  threads (agent sessions it starts, shown indented under it in the sidebar)
  and reports back when they finish or need you. Start one by turning on the
  Coordinator toggle pill in a new chat's setup bar, or choose Coordinator in a
  project header's chat menu or the sidebar main menu (☰).
- **Extensions**: optional views and panels (Code, Browser, Beads, Automate,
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
