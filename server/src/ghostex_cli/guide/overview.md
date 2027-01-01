# Ghostex overview

Ghostex is a desktop workspace for running AI coding agents (Claude Code, Codex,
Grok Build, OpenCode, Pi, OMP, Antigravity, Hermes, and other agent CLIs) side
by side across many projects and connected computers. Every agent runs in a
persistent session that keeps going when the window closes, as a native chat or
in its own terminal; Ghostex adds the sidebar, Inbox, chat view, browser,
editor, Changes/Files views, coordinators, automations, and remote/mobile
access around those sessions.

## Documentation entry points

| Command | What it gives you | When to use it |
|---|---|---|
| `ghostex docs` | Public `ghostex.dev/docs` (search, read, export, open in the Docs window), including the **For Agents** pages | Always-current product docs and workflows |
| `ghostex guide <chapter>` | Installed-release local reference (`overview`, `features`, `settings`, `hotkeys`, `connectors`) | Exact features, settings keys, and hotkeys matching this installed binary |
| `ghostex help guide` | Ghostex Help prompt (workflow for answering user questions and editing settings, themes, and hotkeys) | When acting as Ghostex Help or modifying Ghostex for the user |
| `ghostex agent-guide` | Compact agent quickstart (Live pages, forms, visuals, browser, other agents, secrets, and per-task guides) | First read for any agent running inside Ghostex |

Run `ghostex guide <chapter>` for the installed chapters:

- `overview` — Window layout, Settings map, core concepts, and doc entry points
- `features` — Compact per-feature reference (what it does, how to open/enable it, CLI verbs, gotchas)
- `settings` — Every setting key, type, allowed values, default, and Settings page (use with `ghostex settings`)
- `hotkeys` — Every shortcut action and its default binding (use with `ghostex settings hotkeys`)
- `connectors` — Connecting Slack, Google, GitHub, Linear, and other apps

## The window

- **Left rail**: Always-visible narrow icon column at the far left (**Toggle sidebar**, **Search**, expand **arrow**, and at the foot the account usage switch and **Settings**). Click the arrow for tucked icons (**Remote screen**, **Bots**, **Autopilot**, **Claude**, **Grok Bot**, **Codex Web**, **Hermes Web**, **Freefall**, **Storage**, **Media Gen**, **Docs**, **Usage**) and `⋯` (**Live pages**, **Library** (everything your agents made for you), **Agents Hub**, **Theme** Floating Editor, Commands, Devices, Extensions, Dev servers, Resources, custom Links).
- **Sidebar** (`Cmd+B`): **New session** (`Cmd+N`, with an arrow menu for Terminal, Coordinator, Browser, **AI Adds a Project**, and **New GBot** while GBots are on), **Inbox** (cross-project queue of approvals, questions, Live pages, and finished work), projects and their sessions across connected computers (merged into one list by default unless **Computers** is set to **A tab each**), **☰** sidebar menu (Add Project, **All GBots** while they are on, Sort & Filter, Connect a Phone/Computer, Import Chats, Keep Awake, Send Bug / Feedback, Settings), **Collapse All** in the top row (folds every project of the Space on screen; pressed again it is **Expand Previous** and opens them again; faded while no projects are on screen, for example in All GBots; in a very narrow sidebar it is in the ☰ menu), and optional account usage meters at the bottom.
- **Work area header**: Frameless top bar with Back/Forward, project/session breadcrumb, **Start** (while the Actions extension is on), **Session Details** (context ring), **⋯** (**Work**, which opens the chat's work items, **Open** (while Open In is on), **Commit**, the other unpinned controls and **Customize**), and command terminal / view panel toggles. Right-click a control to unpin it into **⋯**; point at its row there and press the pin to put it back. **Customize** has a switch for each too, and one that turns **Work** off. Pins are per computer.
- **Work area & Views**: Session grid on the left (each pane shows a chat or terminal) and a project-scoped **View panel** on the right (`Cmd+Option+B`) holding **Changes**, **Files**, **Browser**, **Issues**, **Terminal**, **GitHub/Linear**, **Automate**, plus opt-in **VS Code**, **Beads**, **Jira**, **Storybook** and **Canvas** views (**Settings > Extensions**). Drag the divider, expand over sessions (`Cmd+Ctrl+E`), or pop views/sessions out into their own windows.
- **Search / Quick Access** (`Cmd+K` / `Ctrl+K`): Finds chats and message text, Live pages by their words and your answers, projects, files, Inbox items, work items, commands, settings, and saved prompts (`Cmd+P` Chats, `Cmd+Shift+P` Commands, `Cmd+O` Files).
- **Settings** (`Cmd+,`): Standalone window with an icon rail and unified search across all pages. The rail lists a page about something optional (an extension, Dictation, Autopilot, Secrets, Sync and the like) only once it is turned on or set up; until then search finds it, and **Settings > Extensions > More settings** opens it:
  - Top standalone pages: **Updates** (with pending count), **General** (Language, how often you use agents in the terminal, the app font and Scale, and starting with your computer).
  - **Interface**: Themes, Sidebar, Sessions, **Broadcast Mode** (hides secrets/emails/IPs while streaming or recording).
  - **Working**: Chat, Chat Box, Chat Transcript, Boosts, Terminal, Files & Links, Browser (with its profiles), Projects.
  - **Input**: Hotkeys, Dictation (Hex 3 / Hey Ghostex), Voice Agent.
  - **Agents**: Agents, **Background model** (fast model for auto-naming, commit messages, Catch Me Up, GBot memory), **Media Gen** (what pictures, videos and sounds cost, which model makes them, plans and keys), Coordinators, Agent Permissions, Autopilot, Secrets (1Password), Integrations, Browser Use, Computer Use, Grok Bot.
  - Standalone: **Accounts** (Claude/Codex multi-account, usage limits, Privacy, CLIProxyAPI hubs).
  - **Devices**: Your devices (map, computers, phones, this screen), Ways to connect (Easy Connect, Tailscale, SSH), Remote screen (while it is on).
  - **Connect**: Sync, Shared Chats (Collab), Share Links.
  - **System**: Permissions (what macOS allows; Mac only), Notifications, Power & Sleep (Keep Awake, Auto Sleep, Memory guard).
  - **Extensions**: Extensions catalog (**Built-in**, **Views**, **Panels & menus**, **Staff picks**, **Beta**, **Community**) plus each enabled feature's own page: **Workspaces**, **Cloud Boxes**, **Connectors**, **Actions**, **Open In**, **Beads**, **Storage** (disk treemap & auto-cleanups), **Grok Bot Embed**, **Freefall** (voice & screen agent), **Default Apps**, and **Debugging**.
  - Bottom standalone page: **About** (usage analytics, Reset all settings).
- **More windows & Dialogs**: `Cmd+Shift+N` (`Ctrl+Shift+N`) opens additional full windows; right-click a session > **Popout** puts it in a mini-window.

## Key concepts

- **Project**: A folder (single-repo, multi-repo, or git worktree) in the sidebar with its own sessions, views, extra folders, and defaults. Chats outside any repo are under **Chats**.
- **Session & Session Chat**: One persistent chat or terminal running an agent conversation (survives app restarts). Native chats render directly in Session Chat; Terminal-based sessions toggle between chat and terminal (`Option/Alt+G`). Agents can render **Ghostex visuals** (charts/tables/stats), **Ghostex forms** (structured questions), and **Live pages** (interactive HTML pages).
- **Spaces vs. Workspaces**:
  - **Spaces** (**Settings > Sidebar**, `ghostex spaces`) are lightweight visual tabs in the sidebar for grouping projects (e.g., by area or focus), alongside **Home** and **Active projects**. Projects in different Spaces still share the same workspace settings.
  - **Workspaces** (off by default, **Settings > Extensions > Workspaces**, `ghostex workspace`) are full isolation boundaries (e.g., Personal vs. Work). Each Workspace keeps its own projects, Spaces, **Connectors**, Linear/Jira keys, primary issue tracker, Claude and Codex accounts, team Slack/Convex backend, and Browser cookies.
- **GBots vs. Bots**:
  - **GBots** (beta, off by default, **Settings > Extensions > GBots**, `ghostex gbots`) are Ghostex's own persistent AI bots (led by Ghostex AI) that run on any configured coding agent CLI with custom `SOUL.md`, auto-saved memory, scheduled routines, departments, voice calls, remote/Cloud Box execution, and a local Bot API.
  - **Bots** (off by default, **Settings > Extensions > Views > Bots**) is a dedicated sidebar mode solely for external **Hermes CLI** profiles (`~/.hermes/profiles`) and their cron run feed.
- **Coordinator & Ghostex AI**: A **Coordinator** is a project-level lead agent that delegates tasks to parallel worker sessions ("threads") and rolls their approvals, questions, and work items into one Inbox and Work panel. **Ghostex AI** is the always-on top-of-sidebar meta-agent (one per computer) that oversees all projects, sessions, and connected computers.
- **Extensions & Built-in features**: Optional features and views (**Actions**, **Cloud Boxes**, **Connectors**, **Workspaces**, **Beads**, **Automate**, **VS Code**, **GBots**, **Freefall**, **Storage**, **Bots mode**, **Ghostex Flow**, **Floating Capture**, etc.) live in **Settings > Extensions** (Ghostex Flow has its own page, **Settings > Flow**) and can be listed or toggled with `ghostex features [on|off <name>]` (turning one on asks the user to approve).
- **gxserver**: The local daemon owning sessions, projects, settings sync, automations, and the API used by the desktop app, `ghostex` CLI, web build, and mobile apps. Remote machines run their own `gxserver`, connected over Easy Connect or SSH.

## The `ghostex` CLI

`ghostex` (alias `gx`) ships with Ghostex. Run `ghostex --help` for the grouped everyday command catalog (`ghostex --help --all` includes internal and remote-client RPC plumbing), `ghostex <command> --help` for one command's flags, `ghostex settings` / `ghostex features` / `ghostex theme` / `ghostex changes` to inspect or change Ghostex cleanly, and `ghostex agent-guide` for the agent quickstart.
