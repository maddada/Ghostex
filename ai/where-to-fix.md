# Where a fix or feature belongs

Put the change where the wrong decision is made, not where the symptom shows up. Ghostex runs on several clients at once (the desktop app, the GPUI web build, the Android app, the `ghostex` CLI, remote computers), and they all go through the same daemon. A fix in one client's UI leaves every other client broken. A fix in the daemon or in a shared core fixes all of them at once.

## The first question

Before editing, ask: **would the web build, the mobile app, the CLI, or a remote client hit the same problem?**

- **Yes, or not sure:** the fix goes in gxserver or a shared core (layers 1 to 3 below).
- **No, it really is one client's layout, input, or platform I/O:** the fix goes in that client (layers 4 and 5).

If you still put a fix in a renderer or in one app when a lower layer could own it, say why in your report.

## The layers, lowest first

Work down the list and stop at the first layer that can own the change.

### 1. gxserver (`server/src/`)

gxserver owns everything about an agent session, so almost every agent or terminal bug belongs here:

- what gets typed into a session's terminal, and when (sends, interrupts, clears, slash commands, dialog answers)
- reading an agent's screen and TUI state (composer detection, dialogs, pickers, the rewind flow)
- agent hooks, activity (working, idle, needs input), transcripts and how they are decoded
- session lifecycle: create, fork, resume, sleep, wake, rename
- git and worktree operations, persisted settings, accounts
- every `ghostex` CLI verb

Example (2026-09-24): pressing Escape a few times in the chat sent Claude a double Escape, which opens its rewind picker and hid the input box. The fix limits interrupt Escapes to one per second inside gxserver (`server/src/session_chat_claude_interrupt.rs`), so desktop, web and phone were fixed with one change.

### 2. Session daemons: zmx and wmx

How a terminal session is held (attach and detach, resize, the 200-column resting grid, history and refresh, visibility OSCs, persistence, client leadership) lives in the session daemons:

- **zmx** (`.dependencies/zmx/`) on macOS, Linux, and Windows under WSL.
- **wmx** (`.dependencies/wmx/`) on native Windows (PowerShell, ConPTY).

Change both, or say why the other is unaffected. Ghostex-specific startup and paths stay in gxserver (`server/src/zmx/`, `server/src/zmx/scripts_windows.rs`), never in the daemons. Read `ai/zmx-wire-generation.md` before touching zmx IPC.

### 3. Platform-neutral Rust cores (`packages/`)

Client-side state and rules that the daemon does not own live in Rust crates with no I/O, no threads and no clock. Desktop and the web build use them natively; the phone runs `gx-chat-core` as WebAssembly in a hidden WebView (`packages/gx-chat-wasm`).

- `packages/gx-core`: the sidebar store: rows, focus, menus, drag, action plans.
- `packages/gx-chat-core`: the chat brain: the document the chat draws, drafts, the queue, questions, pickers, transcript decisions.
- `packages/gx-protocol`: the typed gxserver wire protocol shared by every Rust client.
- `packages/settings-catalog`: Settings search rows, setting defaults, option tables and the hotkey catalog, read by native Settings, Quick Access, `ghostex settings` and the Help generator. The phone's Settings search keeps a copy of its words (`cargo xtask generate-mobile-settings-search-words`), and the release preflight fails when that copy is stale.

### 4. Renderers

Layout, input and pixels only, no product rules:

- `apps/desktop/src/app/native_chat/` (chat), `native_sidebar/` (sidebar), `native_kanban/` and `native_automate/` (board and automations), `render/workarea_header/` (work area header).
- `apps/gpui-web` compiles the desktop's own renderer files through symlinks. Never fork a renderer file for the web; add a web stand-in only where the README says to.

### 5. Host glue

Sockets, storage and timers for one platform, and nothing else:

- `apps/desktop/src/app/gx_chat/` (feeds `gx-chat-core`), `apps/desktop/src/app/gx_store/` (feeds `gx-core`), `apps/gpui-web/src/app/gx_store/`.
- `packages/client-storage/` owns storage ownership, validation, budgets and recovery rules for every host.

A chat bug about the session itself (what reaches the terminal, what the agent's screen shows, what the transcript says) is a gxserver fix. Chat rules: `ai/chat.md`.

The desktop app has no JavaScript engine or service, and gets none: extension JavaScript runs only in gxserver's QuickJS (`server/src/extensions/script/`).

## No fallbacks where the behaviour itself should be corrected

Fallbacks add complexity and hide issues, so they are for rare cases only. Wrong: a font permission is blocked, so the helper falls back when the font sources fail to load. Right: don't make those font sources where they can't be used.
