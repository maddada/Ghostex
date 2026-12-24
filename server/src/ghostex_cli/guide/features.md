# Ghostex features

Hand-written companion to `settings.md` (generated) and `hotkeys.md`
(generated). When you add or rename a view, a sidebar surface, a
session capability, or a CLI verb that users interact with, update the matching
section here in the same change.

Each section ends with "Related settings" so the helper can turn an
explanation into a change with `ghostex settings set`. It saves through the
running Ghostex app; on a computer without the app (one that runs only
Ghostex's server) the server saves it itself.

Settings shows its less common rows in **Power User Flags**, at the bottom of a page,
only when Settings > Experience is set to Advanced. When a setting named here is not on
its page, look there, or search for it in Settings.

Context menus share the sidebar's rounded appearance and follow the current
light or dark theme. Click a submenu to open it, and click the same row again to
close it; it stays open as you move the pointer across other rows. Long menus
scroll vertically to keep every action reachable, without a horizontal
scrollbar.

## Views (tabs in the view panel)

Views open beside your sessions, in a panel with its own tab strip, and a
project can keep several of them open at once. The strip is the top row of the
panel and shares that row with the work area header, so the tabs sit over the
view and the header's breadcrumb and buttons over your sessions. Expand a view
over the Agents Panel and the strip moves to its own row under the header. The tabs belong to the project,
so switching sessions leaves them alone and coming back to a project brings the
same tabs back. Option/Alt+1 through 9 jump to the tabs in the order they appear
in the strip; direct built-in view shortcuts can be assigned in Settings >
Hotkeys, and hovering a tab shows its shortcut. Views other than Agents are
extensions: they load on demand, sleep when idle (Auto Sleep), and can be hidden
or reordered in Settings > Extensions. VS Code, Beads and Automate are off on new
installs: turn them on there.

The **+** button right after the last tab opens another view. Its top row,
**Browser Tab**, always opens a new browser tab. Below it is every other view:
clicking one opens it, or switches to its tab if it is already open. Then comes
**Hidden here**, which lists the views you hid in this project and brings one
back in a click, then **Customize**. Close a tab with its **x**, with a middle
click, or from its menu. Browser has no view tab of its own: the same row
carries its page tabs, one per open page, so a page you have open reads as a tab
beside the views (with Browser pages set to In their own row, see Browser below, it has
one tab instead). The row is one order: drag any tab, a view or a page, anywhere
in it, and it scrolls sideways once the tabs run out of room. Right-click a tab
and choose **Pin tab** to shrink it to its icon and keep it at the left of the
row; a pinned tab has no **x** and ignores a middle click, so it closes only from
its menu, and **Unpin tab** puts it back. Closing the tab you are looking at
shows the tab next to it in the row, the one to its right or else the one to its
left, whether that is a view or a page. A page that another page opened (a link
or an image that opens in a new tab) goes back to that page instead, if it is
still open and you have not switched tabs since.
Only the view you are looking at, and the two you came from most recently, stay
loaded; the rest keep their tab and wake when you click them.

The buttons at the far end of the strip open the view's page in your system
browser (**Open Externally**; for Beads, **Open in New Window** moves it to a
window of its own) and **expand** the panel over the Agents Panel so it
has the whole work area (Cmd+Ctrl+E, `expandViewPanel`). The **+** joined to the
expand button **expands it fully**, hiding the sidebar as well
(Cmd+Ctrl+Shift+E, `expandViewPanelFully`). The same buttons bring everything
back.

The third part of that button, **Pop out side panel**, moves the whole side
panel, its tabs and every view in them, into a window of its own, for a second
monitor. Web pages load once more as they move, so a page that was mid-form
starts that form again. The window's title bar is the panel's tab strip, with
the project's name before the tabs and two buttons after them: the pin keeps
the window above other apps (**Keep on Top**; not on Linux Wayland) and **Bring
Back** puts the panel back on the right of the main window with the same tabs.
Closing the window brings it back too. Each project has its own window, and it
keeps showing that project, every tab working as usual (Browser, Files,
Changes, Code and the rest), while the main window shows another one, so two
projects' panels can sit in two windows. A window that was open when Ghostex
quit opens again with its project. While the panel is out, the main window's
side panel button (highlighted, with a small arrow) brings its window to the
front, and a view or link opened for that project from the main window opens
in that window. The **pop out button** right of that toggle in the work area
header is always there: it pops the project's side panel out, or brings its
window to the front when it is already out. Pop out and bring back is also in
Cmd+Shift+P (**Pop Out Side Panel**, `popOutSidePanel`, no key by default; set
one in Settings > Hotkeys).

To pop out one browser tab instead, right-click it and pick **Pop Out**. Its
page moves live into a small window with its title, the pin (**Keep on Top**)
and **Bring Back**; the panel shows its next tab. Another tab popped out from
the same project joins that window as a second tab, each with its own Bring
Back arrow. Closing the window sends its tabs back to the panel. Like the side
panel's window, it stays open while the main window shows another project.
Popped-out tabs go back to the panel when Ghostex restarts.

The **view panel toggle** in the work area header (Cmd+Option+B,
`toggleViewPanel`) opens and closes the whole panel; opening it comes back to
the view this project last had open, and shows **Open a view** when the project
has no tabs yet. Closing it leaves your sessions at full width. When the window
is too narrow for the sidebar, your sessions and an open view side by side, the
sidebar hides itself (your sidebar setting stays as it was) and comes back when
the window is wide enough; meanwhile hovering the window's left edge or pressing
the sidebar button slides it in over the work area. The header itself
carries the project breadcrumb, Start, Open and Commit, and the
command terminal toggle. **Toggle sidebar** is the top button of the
rail and stays there while the sidebar is shown, hidden or sliding out. On a
Mac the window's red, yellow and green buttons always stay in the window's corner,
with Toggle sidebar right below them (see The rail).
The sidebar's top row also moves the window when you drag it. When an update is available, a download button
appears just before the project name. On Linux the button opens the release
notes with the command that updates Ghostex the way it was installed (for
example `yay -S --noconfirm … ghostex-bin` for the AUR package, or a download
plus `sudo apt install -y` for the .deb or `sudo dnf install -y` for the .rpm),
with **Release page**, **Copy command** and **Run in terminal**. The command
needs your password, so Ghostex never runs it itself: **Run in terminal** opens
a new terminal in No project with the command typed in, and you type your
password and press Enter there (any agent can check the command first). It
answers every other question itself, and when the install finishes it ends with
`ghostex app-update restart`, which quits Ghostex and opens the new version
(only if Ghostex was open; terminals and agents keep running). Settings >
Updates shows the same command on Ghostex's card, with Copy command, Run in
terminal and a Release page link; another Linux computer's card shows its
command the same way, and its Run in terminal opens that computer's No project
terminal here. On the phone, the computer's Ghostex row in Devices has the same
buttons. From a shell, `ghostex shown-command open linuxUpdate` opens that
terminal too.
The tarball, or a copy no package manager installed, gets only the release page
(**Open download page**). Linux downloads come
for x64 and for ARM64 (aarch64) computers, each as a .deb, an .rpm, a portable
.tar.zst and an AppImage on the release page; pick the one that matches your computer's processor
(`uname -m` prints x86_64 or aarch64). The AppImage needs no install: make it
executable and open it, and it copies Ghostex into `~/.local/share/ghostex/appimage`
and runs it from there, so agents keep running after the window closes. It can download
and install its own updates; opening a newer AppImage replaces that copy too. Without FUSE it stops with
"Cannot mount AppImage": install the `fuse3` package, or start it with
`--appimage-extract-and-run`. Windows comes as an installer only, for x64 or
ARM64. Download it from the website, or install from PowerShell with
`irm https://ghostex.dev/install.ps1 | iex`: the script picks the installer for
your PC, downloads it from GitHub, checks it against the SHA-256 digest GitHub
publishes, refuses to run it if they differ, and runs it. It isn't a browser
download, so Windows shows no SmartScreen prompt, and it changes no security
settings. From 11.3.0 the installer and the app are signed; Windows names the
publisher "Open Source Developer Mohamad Yahia Youssef". The certificate is
new, so an installer downloaded in a browser can still get "Windows protected
your PC" until it builds a reputation: click More info, then Run anyway. WinGet
has it too: `winget install --id maddada.Ghostex --exact`. The portable zip is no longer published. A portable copy you already unpacked keeps
updating in place, keeps all its data in a `GhostexData` folder next to itself and
runs beside an installed Ghostex without sharing its sessions, settings or
projects. It uses the agent hooks the installed Ghostex set up (its Settings lists
them as installed by another Ghostex) instead of rewriting them.

**Open a view** is the picker the panel shows when nothing is open in it. It
lists every view you can open here: the built-in views first, then your own views
and extensions. Press a view's letter to open it (C for VS Code, B for Browser, K for
Beads, U for Automate, D for Files, G for Changes, T for Terminal, W for Issues, V for Canvas, S for Storybook) while the picker is in front. Views you hid
for this project are not in the list; **Manage your extensions** at
the bottom opens their settings, and **Hidden here** on the `+` menu brings one
back. Closing the panel's last tab closes the whole panel; to bring the picker
back instead, turn off **Close side panel with its last tab** in Settings >
Window & Layout > Power User Flags (`closeSidePanelWithLastTab`, on by default).

While a view in the side panel has focus, the session shortcuts act on that view
instead of the session beside it: Cmd+W or Cmd+Shift+Backspace closes its tab,
Previous/Next Tab in Pane (Cmd+Option+[ and ]) steps through the panel's tabs,
Sleep and Reload sleep or reload the view, Cmd+F searches in Files or Beads, and
Cmd+R renames the file open in Files.

**Issues** (called Work before) lists the tickets and pull requests of the
window's projects (Linear tickets, GitHub issues or Jira issues, whichever the
workspace's primary tracker is; see Issues Workflow under Git and worktrees). Open it from
**Open a view** (it is listed once Issues Workflow is set up: a Linear API key,
a Jira sign-in, or `gh` signed in), where the Alt+number view hotkeys reach it by its place in the list, or by clicking a ticket or PR chip on a
session's card. It is one list,
newest change first, and it opens with **Assigned to me** on (**Mine** on a narrow
panel). Under the search box, **All | Linear issues (or GitHub or Jira issues) | PRs**
picks what the list shows. **Filter** on the right (a number shows how many are
set) holds the state, the repo, the project (a Linear project, or a GitHub
Project in a GitHub workspace) and **Only in my sidebar** (work one of your
sessions is linked to). In a GitHub workspace where `gh` cannot read
GitHub Projects yet, a notice shows the command to run (`gh auth refresh -s
read:project`) with **Copy**; close it and it stays closed. A PR that
belongs to a ticket shows on the ticket's row; a PR with no ticket gets its own
row marked **No ticket**. A green dot means one of your sessions is working on it
right now. **View**, next to Filter, holds the sort order and **Group by**, which sorts the list into groups by Status, Repo, Project,
Assignee, Type (tickets, issues, PRs without a ticket), Pull request (no PR,
draft, checks failing or pending, ready, merged) or Updated (today, yesterday,
this week, older); click a group's header to fold it, and the list remembers
your choice (None keeps one list). Each row's second line starts with the
owner's picture, then the repo, the PR, and the Linear project (or GitHub
Project) last. Click a row's ticket ID, PR number, repo name or project name to
open that page (the ticket, the PR, the repo on GitHub, the project) in the
app's browser. Click anywhere else on a row, or a ticket or PR chip on a session card, to see its
details: the ticket and its latest comments, the PR with each check by name,
its reviews and its description, videos (Loom, YouTube and video files play right there), the
sessions linked to it, and where it is in your team's flow (Ticket, Slack
thread, Session, PR, Video, Review comments, CI, QC package, Validation).
Descriptions, comments and Slack messages show formatted the way Linear, GitHub
and Slack show them (headings, bold, lists, checklists, tables, code and links).
Steps Ghostex cannot see, such as the video OK, show a question mark instead of a tick,
and so does an optional step that isn't done yet (Slack thread is optional, since
not every ticket has one); the next step never waits for an optional one.
In a Work workspace connected to its team (see the team backend under Git and
worktrees), each row shows how many Slack threads the ticket has, and the details
show every thread: its channel, the first message and the latest replies with who
wrote them and when, files, links, and Loom or YouTube videos that play right
there, with **Open in Slack**; the ticket's working thread is marked as such.
Slack thread is ticked once the ticket has a working thread (click the step to open it), and
Validation once the request shows up in a watch-only channel or a session posted
the final result. **Conversations** also lists the sessions your teammates (and
you, in the cloud or on another computer) run on the ticket, with **Open in
Claude** and **Open in terminal** for a cloud session; watching a teammate's conversation is not available
yet. Without a team, as in a Personal workspace, these stay as they are. To
change the steps, open Settings > Workspaces and use
the workspace's **Team-flow steps**: reorder, rename or remove steps, tick
**Optional** on a step the team can skip, add one with
the rule that marks it done (for example "The pull request has a label" with
`READY-FOR-QC`), then **Save steps**; **Reset to default** goes back to the
default flow. In a workspace connected to a team the steps are the team's, shared
by every teammate, and only the team's owners can change them. **Open chat** shows the session linked to the ticket;
**Start chat** starts one in a new worktree on the ticket's branch, linked to it,
and sends nothing. Its arrow opens a menu: Start chat (where you also pick the
agent and the project), **Link to current session**, which adds the ticket to the
links of the session you have selected in the sidebar without removing its other
links (a notice in the middle of the view offers **Undo**; it is greyed out with the reason when no session is
selected, the session is on another computer, or, for a pull request, the session
already has a different PR), and **Start in cloud**. **Start in cloud** (also its
own button next to Start chat) lists the clouds Ghostex can start in, Claude Code
for now: pick one and a box shows the task Ghostex wrote from the ticket (its ID,
title, link, a short part of its description, the branch to work on with a pull
request linked to the ticket, and your team's instructions in a team workspace).
Edit it and click **Start**; the session runs on the ticket's branch (or creates
it when GitHub does not have it yet) on your Claude account (the one your
project's last cloud session used, otherwise your account for new sessions),
gets a sidebar row like any Claude cloud session (see Claude cloud sessions)
with the ticket's chip, and shows under **Conversations** as yours, with **Open
in Claude** and **Open in terminal**. The project needs a GitHub remote. From a
terminal: `ghostex issues start SPX-1245 --cloud [--prompt-file task.md]`. **New ticket** at
the top creates a Linear ticket or a GitHub issue (see Create Linear Ticket
under Git and worktrees) and the list picks it up right away; in a Jira
workspace it opens Jira's own Create page in your browser. The Issues view is
part of the desktop app; the web version opens a chip's link instead.

**Changes** (on by default, listed right after Files) shows what changed in the
project as one diff you scroll through.
The scope button on the right of the toolbar picks what it shows: **Whole branch**
(the default) shows everything the branch changed, committed or not, compared with
where it left its base branch (main, or develop when the branch came from there);
**Uncommitted only** shows only what is not committed yet; **Against a branch**
compares with any branch you pick; **One commit** shows what a single commit changed
(nothing can be reverted there). New files are included.
The file count in the toolbar opens a list of the files; picking one unfolds it and
scrolls its header to the middle of the view. Each file's header stays pinned at
the top while you read it; click a header to fold the file, and tick **Viewed** to
fold it until it changes again. The toolbar
switches between Unified and Split, wraps long lines and hides whitespace-only
changes. The flask button (**Hide test files**) leaves test files out, so you can
review an agent's change without its tests: files named like `foo_test.go`,
`button.test.ts`, `user.spec.rb`, `test_parse.py` or `FooTests.swift`, and files in
`test`, `tests`, `__tests__`, `spec`, `testdata` or `fixtures` folders. A line at
the top says how many are hidden, with **Show** to bring them back; a commit still
includes them. The choice is remembered (Settings > Files & Links > Power User Flags >
**Hide test files in Changes**, `changesHideTestFiles`, off by default) and the
phone's Changes screen starts the same way. To comment for the agent, hover a line and click **+**, or drag across
lines and click **Comment**; write the comment and press Cmd+Enter (**Add to
chat**). Each comment joins the chat box of the session you last clicked in the
sidebar as a pill, after whatever is already there; when you send, the agent gets
the file, the lines and your comment, and the sent message shows the same pills.
A session showing its terminal gets the comment pasted as text instead. The
comment stays on its lines as **Sent** until those lines change
or you click **Resolve** (**Show resolved comments** brings old ones back). Drag
across lines and click **Copy** (or Cmd+C) to copy them without line numbers.
Hover a hunk for **Revert**, or right-click a file's header for Copy Path, Open in
Files, Open File/Folder Location and **Revert file…**; both ask first. When the
project has uncommitted work, the commit bar at the bottom takes a message (leave
it empty and the agent picked beside it writes one) and the files ticked in the
list; its main button runs **Commit**, **Commit & Push** or **Commit, Push &
Create PR** (on the default branch that first moves the work to a new branch named
from the message), and its arrow also offers **Multiple Commits** (the agent splits
the work into commits) and **Merge into main…** on any branch other than main.
Keys while the view has focus: J and K step through hunks, ] and [ through files,
C comments on the current hunk, V marks the file viewed, O opens it in Files and
Esc clears the selection. The header's Commit button, the Git menu's Commit, Push
and Create PR open this view (Commit and Push on Uncommitted only, a pull request on
Whole branch). On a GitLab project the same buttons say MR and use the GitLab CLI
(`glab`); a self-hosted GitLab is recognized when its address contains "gitlab" or
when you have signed in to it with `glab auth login --hostname <host>`. A chat's **Review all** and Session details' Changes card follow
**Open file changes in** (Settings > Files & Links > File opening,
`fileChangesOpenTarget`): **Changes view** (the default) opens Changes scrolled to
the card's first file, on Uncommitted only when that file has uncommitted edits and
Whole branch otherwise (Session details opens Whole branch); **VS Code** opens the
VS Code view. When the chosen view is turned off the other one opens, and when both
are off a notice says so, with a button to the views' settings. Opening a file to
edit it keeps following the other File opening settings. In
Ghostex Web the right-panel button in the header shows Changes beside the chat.
Hide it with `changesViewTabHidden`; give it a key with the **Switch to Changes**
hotkey (`switchChangesView`).
On the phone, **Changes** in a session's ⋯ menu or its long-press menu opens the
same diff for that session's project, read-only: the same four scopes
(the same scope button, at the top right), the file list with its counts, headers that stay pinned and fold when tapped, and pull
to refresh; hold a line to copy it.

Right-click a view tab to choose where that view appears and what happens to it.
**Reload** refreshes the clicked view, **Sleep** unloads it while keeping its tab (Code also stops its editor
server; choose **Wake** or click the tab to bring it back, and Resources can stop
Code too without closing Ghostex), and **Open externally** opens its page in your
system browser (for Beads it reads **Open in new window** and moves the view to a
Ghostex window of its own; see Project board). **Configure ▸** holds what a view can change about itself: **Modify
home URL** for a website view, and **Command output** and **Configure view** for
your own project views (Configure view opens that view's editor in Settings >
Extensions and focuses its name field). **Show in ▸** holds **This Project** and
**This Space**, which are ticks: unticking one hides the view there and leaves
it everywhere else (the space row is absent when the project is not in a
space). When the view on screen is hidden like this or turned off in Settings,
the panel moves to the tab beside it, as closing its tab would.
**Choose where it's shown…** at the bottom of that submenu opens the
view's full scope editor in Settings > Extensions. **Close tab** removes the
view from the strip.

- **Agents**: the terminal grid. Panes run agent CLIs or plain shells, split
  horizontally or vertically. There is no tab bar above a pane: the sidebar is
  the list of sessions, selecting one shows it in the focused pane in place of
  the session that was there, and a session already on screen in another pane
  is focused there instead. To split, drag a session row from the sidebar onto
  the left, right, top or bottom edge of a pane (terminal or Session Chat); drop
  it in the middle of a pane to show it there instead. Dropped on a chat's
  chat box, the row is typed there as a link to the session instead of
  splitting. Only sessions of the project on screen can go into its panes: a
  pane under a session from another project dims and says it can't split there. You can also press
  Option+Shift+D to move the focused session into a pane on the right. While the screen is split,
  the focused pane has a small bar along its top: click it for Close Pane (the
  sessions keep running) and Merge All Panes, or drag it to move that session
  onto another pane's edge (a new split) or its middle (it takes that pane's
  place), and the pane it left closes. Each pane can show the raw terminal or
  Session Chat. Cmd+N starts a new chat draft in the active project (or No
  project when no project is open), using your last-used agent for that project in
  your default view (Chat or Terminal). In Chat View, the setup bar above the
  message box lets you change the project (Option+O), computer (Option+M),
  folder or worktree or Cloud Box (Option+W) and branch or box (Option+B), or
  toggle **No project** (moves the draft to No project) and **Coordinator**
  before sending the first message. The agent, model and effort are picked from
  the model pill at the bottom left of the message box (Option+P, or Option+A),
  which has a tab for each agent.
  Cmd+Shift+T opens a new
  terminal, Cmd+T always opens a new browser tab, Cmd+Ctrl+Shift+F forks the
  focused session, and Cmd+D splits (from a session in a sidebar folder, the new
  session joins that folder). Cmd+R renames the focused session,
  Cmd+Shift+A (or Option+Shift+S) sleeps it, and Cmd+Shift+Backspace (or Cmd+W)
  closes it. On Windows and Linux use Ctrl for Cmd, except that fork is
  Ctrl+Alt+Shift+F and rename is Ctrl+Shift+R, because Ctrl+R belongs to the
  terminal. While a terminal has the keyboard, the Terminal focused hotkeys
  apply instead (Settings > Hotkeys > Terminal focused). On macOS they are the
  same keys. On Windows and Linux they follow Ghostty and leave the plain Ctrl
  keys to the program in the terminal (Ctrl+W deletes a word, Ctrl+D ends
  input): Ctrl+Shift+C and Ctrl+Shift+V copy and paste, Ctrl+Shift+A selects
  everything, Ctrl+Shift+F finds, Ctrl+Shift+W closes the tab, Ctrl+Shift+O
  and Ctrl+Shift+E split right and down, and Ghostex's own keys there are
  Ctrl+Shift+D for a new session, Ctrl+Shift+L for a browser tab, Ctrl+Shift+B for the sidebar,
  Ctrl+Shift+I for notifications, Ctrl+Alt+Shift+P to search sessions,
  Ctrl+Shift+Y for files, Ctrl+Alt+H for Search Chats and Ctrl+Alt+/ for
  Hotkeys. A key you changed (or cleared) in the normal sections also applies
  in a terminal until you set that action's Terminal focused row. Every binding
  in either section can be changed or cleared on its own, and the same keys may
  be set in both; `ghostex settings hotkeys` takes `--terminal` for the
  Terminal focused ones. Cmd+Shift+M (Ctrl+Shift+M on
  Windows and Linux) takes the keyboard out of the terminal (Unfocus
  Terminal), so the other hotkeys apply, and pressed again puts it back in the
  terminal that had it last (Focus Last Terminal). Cmd+Shift+J (Ctrl+Shift+J on
  Windows and Linux) moves the keyboard to the sidebar's session list (Focus
  Sidebar), showing the sidebar first if it is hidden: the arrow keys move
  through the sessions and Enter opens one, and Escape or the same key gives the
  keyboard back to where it was. While the VS Code view itself has keyboard focus, Cmd+N
  goes to VS Code instead (New File).
  In the sidebar, Tab and Shift+Tab move through its buttons, headers,
  filters and session rows in the order they are drawn, and the one with the
  keyboard shows a ring: Enter or Space clicks it, Up and Down move between
  session rows, Home and End jump to the first and last row, and Escape gives
  the keyboard back. Tab from an empty chat box moves on to the sidebar's
  Search. Buttons that show only while you point at a row, and right-click
  menus, can't be reached this way yet.
  Closing a session that is busy (an agent in the middle of a turn, waiting on
  your answer to a question or approval, or still running background work) or
  a coordinator asks first, naming what closes; an idle session closes at once.
  The sidebar row's x, a tab's x, Cmd+W, the tab menu's Close Others, Left and
  Right, and Running Sessions all ask that way. Settings > Sessions >
  Power User Flags > Confirm before closing a session changes that: Smart (the
  default, as above), Always (every session asks, idle ones too) or Never (no
  dialog, and a menu's Close skips its "Are you sure?" too) (`confirmSessionClose`). A closed session's conversation
  stays in Previous Sessions, where you can restore it. In a right-click or ⋯
  menu (on the computer) and in the phone's menus, a row that closes, deletes
  or removes something (Close, busy or not, Close Below, Close Inactive, Close
  Project, a group's Close and Close All, Delete in the Files list and on a
  Kanban card, Close Other Tabs, Quick Access's Delete Session, a department's
  Remove Department, and Restart, Quit and Quit & BG Service in the sidebar's
  menu) asks instead:
  it changes to "Are you sure?" in the same spot on the first click and acts on
  the second. A second click faster than a fifth of a second is ignored, and
  the row goes back after about 4 seconds or when the menu closes. Quick
  Access's Commands do the same for Session: Close, Restart Ghostex, Quit
  Ghostex and Quit Ghostex & BG Service: the first Enter or click changes the
  row to "Are you sure?" and Quick Access stays open; the second runs it. The
  row goes back when you move to another row or type.
  Starting a new session always creates a new one; empty sessions stay in the
  sidebar until you close them. A Power User Flag on Settings >
  Sessions, Close empty sessions when starting a new one
  (`closeEmptySessionsOnNew`, off by default), changes that:
  with it on, starting a new session in a project (the hotkey, New session, a
  project header's chat button or menu, or a project on the
  phone) also closes that project's other sessions that are still completely
  empty: nothing sent, no chat draft, nothing queued, and no text in the agent's
  input box. It only applies when Chat is the default view for that agent; with
  Terminal as the default view it never runs. Once you type or send something a
  session stays like any other.
  Cmd+Option+Arrow moves focus between the session panes and the Commands pane;
  it skips the view panel.
  Hotkeys: `createAgentSession`, `createSession`,
  `openBrowserPane`, `forkSession`, `renameActiveSession`, `sleepFocusedSession`,
  `closeFocusedSession`.
- **VS Code**: the built-in VS Code based editor (code-server). Opens files from
  chat links, `ghostex edit <file>`, and Open In. `ghostex edit` opens a file in
  its project's VS Code view, and a file that is in no project in the VS Code
  view of the project on screen, without adding a project. Use VS Code settings
  (on by default) links this computer's VS Code settings, keyboard shortcuts,
  snippets, MCP servers and tasks into it; the line under the switch says which
  were found; when VS Code isn't on this computer, a yellow i beside the
  switch says so instead. No sign-in is needed: it reads
  this computer's VS Code files, and the code view has Settings Sync off.
  Extensions don't come over.
  VS Code shows one window per project;
  turn on Open VS Code windows as tabs (Settings > Files & Links >
  Power User Flags) and a window VS Code opens (File > New Window, a folder or workspace
  opened in a new window, or the + after the window tabs) becomes another window
  tab in a row above the VS Code page, so several projects or workspaces stay
  open at once. A folder that already has a window brings that window's tab to
  the front. The windows belong to the project, close with its VS Code tab, and
  are not kept after quitting Ghostex. Middle-click or Cmd/Ctrl-click on a web
  link in VS Code opens it where Open links in says (a Browser tab or the system
  browser) without replacing the editor; a remote project's localhost link opens
  on that computer. The editor is an optional install the VS Code view offers
  the first time it opens; the web runtime (see Browser) installs on its own.
  Once installed, an app update that brings a new version of the editor
  updates it by itself the next time the VS Code view opens (it shows
  Updating VS Code IDE component with its progress), without asking again.
  Each time the editor starts it gets a new private key that only Ghostex
  holds, so its address (127.0.0.1:3777) opened in another browser, or by
  another account on the computer or on a remote host, answers Forbidden.
  Settings: `codeServerLinkVscodeUserConfig`, `codeServerNewWindowsAsTabs`,
  `webLinkOpenTarget`.
- **Browser**: embedded Chromium tabs with profiles, splits, annotations,
  DevTools, and agent control through `ghostex browser` (agents read
  `ghostex browser --help`), which reaches the pages through gxserver with its
  token. Chromium's
  remote DevTools port stays closed, so other programs on the computer cannot
  drive Ghostex's pages, unless Settings > Debugging > Show debug UI controls
  was on when Ghostex started. When an agent opens a page in the Browser, it
  opens in a tab of the agent's project without switching you to it, and a
  toast says which site opened in which project, with **Show** to bring it
  forward. When an agent takes a screenshot of a page you are looking at at a
  set size, the page is hidden behind a picture of itself meanwhile, so it
  never changes size in front of you. When Settings > Browser > Agents open
  pages in is your default browser, an agent's page asks first with a toast:
  **Open** opens it there, **Always** also lets agents open pages there without
  asking from then on (Let agents open and switch pages without asking, which
  only you can turn on), and the **External browser** switch at the toast's
  left (Cmd+Shift+E) sends it to Ghostex's Browser instead when turned off. The
  phone's toast has the same switch and Always.
  The Browser plays WebM (VP9, AV1, Opus) but not H.264 or AAC, so opening a
  link to an .mp4, .mov, .m4v or .m4a file opens it in the system's default
  video or audio player instead, on macOS, Windows and Linux (a file from a web
  address is downloaded to a temporary folder first). A video inside a page
  plays only when it is WebM; one the Browser can't play shows its poster (or
  its file name) with a **Play ↗** button that opens it in the video player.
  **Lend to Agent** (the robot button in the Browser toolbar) hands the tab you
  are looking at to one running coordinator or main agent of the tab's project
  (never a coordinator's worker): pick it from the list, and a message in that
  agent's chat names the tab for its Embedded Browser Use tools, which then
  drive it, signed in as you. A row under the toolbar says which agent is using the tab, and **Take
  back** ends it, after which the agent can no longer reach the tab. Each tab is
  lent to one agent at a time, and each agent holds one lent tab. Without a lent
  tab, an agent's tools reach only its own project's Browser tabs. Its tabs sit in the view panel's tab strip, in
  the same row as the view tabs, and stay there while you are in another view, so clicking one comes
  back to Browser with that tab in front. Each tab shows its page icon and
  title, closes with its own x or a middle click, and drags anywhere along the
  strip to reorder. Right-click a tab for Select Tab, Pin Tab, Sleep (that tab),
  Sleep Browser (every browser tab), and Close Tab. Closing the last browser tab closes the
  Browser the way closing any view does: the panel moves to the next open view,
  and shows the Open a view picker (or closes the panel, with Close side panel
  with its last tab on) when Browser was the last one. **Browser Tab** at the top of the strip's **+** menu opens
  another tab. A tab with no address yet is blank: type or paste an address, or
  pick a running server from the Dev servers panel (the rail's ⋯ menu).
  Set Browser pages to In their own row (Settings > Browser > Pages) to
  show one Browser tab in the strip instead, with the pages as a row of tabs
  under it, like VS Code's window tabs and Files' tabs: click a tab to show its
  page, close it with its × or a middle click, right-click it for the same menu,
  drag it along the row (or onto a page to split it), and use the + after the
  tabs for a new tab. After clicking a tab, the arrow keys step between the
  pages, Delete closes the shown one and Enter goes back to the page. Closing the
  Browser tab hides the Browser and puts its pages to sleep; they come back the
  next time it opens.
  **Open Externally** in the Browser toolbar (the box with an arrow, right after
  the address) opens the page in your system browser, and the toolbar's ⋯ menu
  has **History**, **Page Size**, **Toggle DevTools** and the page appearance
  (Match theme, Light or Dark). Match theme, the default, asks pages for their
  dark look while Ghostex is dark and their light look while it is light (set
  Ghostex's theme to System to follow the computer). A site with no dark look
  of its own stays light. The appearance is what pages are told you prefer, and
  it also colours a page that sets no background of its own: in Dark such a page
  loads dark (#121212) and gets light text (or white under it when its own text is
  dark), in Light it is white with dark text as in any browser. A site that sets
  its own background looks the same in both.
  The toolbar's **Profile** button (the person) picks the page's Browser
  profile: each profile keeps its own cookies, sign-ins and history, so a site
  can be signed in as two accounts. **New Profile...** adds one and
  **Modify...** opens Settings > Browser Profiles, where you rename a profile,
  pick an icon for it (shown on the Profile button and on its pages' tabs) or
  delete it. Delete asks first and names the projects and links still using the
  profile; their pages move to Default and the profile's cookies, sign-ins and
  history are removed. Default can't be deleted.
  Right-click a link or image in a page to open it in a new tab, open the link
  in your default browser, save it (Save link as / Save image as ask where to
  save), copy its address, or copy the image itself; any page download also
  asks where to save. Right-clicking a web or email link anywhere else (the
  terminal, Markdown in Files, the sidebar, Issues, Settings) also offers
  **Open link in default browser** and **Copy link address**; on the phone,
  touch and hold a link in a page.
  To see how a site looks on a phone or tablet, open the Browser toolbar's ⋯
  menu, choose **Page Size** (checked while a phone or tablet size is on) and
  pick a size (iPhone 15 / 16, iPhone 15 / 16 Pro Max,
  iPhone SE, Android, Small Android, iPad mini, iPad) or Full width; the page
  shows at that size in the middle of the pane. In the same menu, Landscape
  turns the device sideways and Mobile user agent makes the page load as that
  phone's browser would (it reloads). Each tab keeps its own choice.
  Saved form values (addresses, things you typed before) are offered as you
  type, but the Browser does not save passwords or sign you in automatically.
  Web links from terminals, chat, and detected dev servers
  open here or in the system browser depending on Open links in; Shift+click a
  link in the chat to open it in the system browser either way.
  A page an agent opens for a project that is not on screen (`ghostex browser open`
  uses the agent's own project) goes to that project's Browser: the project you are
  looking at stays as it is, a notice names the project, and the page is in front
  when you switch to it. The agent's browser tools then work in that page: they
  only use pages of the agent's own project (unless the agent names another page),
  and switching tabs by hand never moves the agent onto your tab.
  The Browser runs on the web runtime (Chromium), which Ghostex
  installs on its own: when it is missing (the first launch, or an app update
  that needs a new Chromium version) it downloads in the background right after
  Ghostex opens, with nothing to press. Until it is in, the Browser, the VS Code
  view, website and extension views, Live pages and HTML, drawing and media
  files in Files say "The browser component is loading…" (with how far the
  download is) and show the page once it is ready, and web links and saved
  Browser actions open in the system browser. If the download fails (offline,
  for example), those places say "Couldn't download the browser component" with
  a Try again link; Ghostex also tries again by itself a few minutes later (when
  you are back online) and at the next launch. It is kept apart from the app, so an
  app update does not download it again unless it needs a new Chromium version.
  Once installed, the runtime starts quietly a few seconds after Ghostex opens,
  so pages open fast. Settings > Browser > Web runtime (Chromium runtime (CEF))
  shows its state and Reinstall, which downloads a clean copy; on Windows a
  Reinstall while it runs is done at the next start. To free its disk
  space, press Uninstall (the trash button) there: the runtime
  and its saved data, including Browser sign-ins, are removed (at the next start
  when it is running), and Ghostex no longer downloads it by itself. While it is
  uninstalled, web links, session links, saved links, Live pages and pages agents
  open go to your default browser; the views that need it (the Browser, the VS
  Code view, Issues, Canvas, website, Claude, Grok Bot and extension views) are
  hidden from the view tabs, the `+` menu, the rail, the sidebar menus and Quick
  Access, and the settings that only matter with it (Browser pages, links,
  sign-ins, the VS Code Editor rows and those views' Customize cards) are
  hidden, so Settings > Browser shows only the Web runtime row; and the
  Extensions store will not install an extension that has web views ("Needs the
  built-in browser, which is uninstalled.", with an Install built-in browser
  button). Install on the same row, or Keep installed before the restart, brings
  it all back. If the
  runtime does not start, the view says why: Retry downloads a clean copy and
  starts it, Details shows the exact reason, and a notice without Retry
  (Browser features unavailable) says what to do and needs Ghostex restarted.
  Annotate the current page
  with Agentation (the pen) in the Browser toolbar; GitHub pages disallow that tool.
  Each element, text or area you pick is captured as a picture along with
  its note, shown in the note box while you write. Send (the paper plane in
  the Annotate toolbar) puts the notes and their pictures into the agent
  session you last clicked in the sidebar: its chat box with the pictures
  attached, or its terminal with their file paths, or the clipboard when no
  session can take them. Nothing is sent to the agent until you send it
  there. Copy still copies the notes as text only. Pictures of images from
  other sites and of frames from other sites can come out blank.
  When a page shows its content inside a frame, such as a Storybook story,
  the Annotate toolbar opens inside that frame so the content itself can be
  selected. Copying or sending annotations clears them afterwards by default;
  the toolbar's own settings panel (Clear on copy/send) turns that off.
  HTML files in the Files view use the same Agentation tool, with the same
  pictures and Send, but with no floating toolbar: Annotate in the file's header
  turns it on, ready to pick, and its buttons sit beside it in the header
  (Pause, Layout, Hide marks, Copy, Send with the number of notes, Clear, and
  Settings for the output detail, mark colour and clearing after Copy or
  Send). In the narrow side panel, Layout, Settings, Open in Browser and Open
  With move into the header's ⋯ menu while Annotate is on. Annotate starts off
  and is remembered per file, and each file's notes are kept across reloads
  and restarts; turning Annotate off keeps them hidden until you turn it on
  again. The Annotate hotkey (Cmd+Ctrl+A on the Mac, Alt+Shift+A on Windows and
  Linux, `toggleAnnotate` in Settings > Hotkeys) turns it on or off while an
  HTML file in Files or the Browser page has the keyboard, and in a Markdown
  file in Files it comments on the text you selected.
  Markdown files use Files selection comments instead (see Files below).
  A page in the Browser or in a website or extension view (Linear, Jira) can open
  another app through its link, such as Okta Verify, Zoom, Teams or an email link:
  Ghostex asks first ("… wants to open Okta Verify.") and opens the app only when you
  choose Open. A link no installed app can open does nothing. The page stays as it was, and
  a Browser tab opened only for that link closes once you answer. Linear sends its
  links to the Linear desktop app when its "Open in desktop app" preference is on;
  turn it off in Linear's Settings > Account > Preferences inside the Ghostex
  Browser to keep Linear pages there. A sign-in page that checks
  for an app on this computer (Okta FastPass looks for Okta Verify this way) asks
  "Allow … to connect to apps on this computer?"; Allow and Don't Allow are both
  remembered for that site in that workspace's Browser (Don't Allow on linear.app keeps
  Linear pages in the Browser instead of sending them to the Linear desktop app). Any
  other permission a site asks for (show notifications, know your location, use the
  clipboard, camera or microphone, and the like) asks "… wants to show notifications."
  with Allow and Block, remembered for that site in that workspace's Browser; a site you
  allow to notify shows real system notifications, and clicking one brings its page back
  in its own project, switching to that project when another one is on screen.
  A sign-in window a site opens (Continue with Google, Apple or GitHub) opens as its own
  small window and closes itself when you finish. These
  questions show as a bar at the top of the page that asked, under the Browser's address
  bar, one at a time; they never block the window, so you can keep working or close it.
  The × (or Escape) means "not now" and remembers nothing, and a question goes away by
  itself when its page moves on or its tab closes. Settings > Workspaces > Site
  permissions > Forget all answers lets every site ask again (if that workspace's Browser
  hasn't opened a page yet, it applies when it does). If the sign-in gave up
  while the question was open, try it again.
  Agents open pages in (Settings > Browser, default Ask) is
  where an agent opens a page it built for you, such as a website preview: the
  Ghostex Browser or your default browser. While it is Ask, the agent asks you
  the first time and offers to save your answer here; once set, agents use it
  without asking. Setting: `agentPreviewBrowser` (`ask`, `internal-browser`,
  `system-default-browser`).
- **Linear and Jira**: open either view from the **+** menu. Paste the workspace,
  project, team, or board URL you want as its home. Ghostex identifies the workspace
  from the address and preserves the full URL, including filters. Previously used
  workspaces are offered when setting up another project. Worktrees follow their
  parent project's home until you choose a different home for that worktree.
  Right-click the Linear or Jira view tab and choose **Modify home URL for…** to
  reopen setup; choose **Follow** to restore the parent home. Middle-click or
  Cmd-click (Ctrl-click on Windows/Linux) a link to open it in a new background
  Browser tab. Settings > Extensions controls visibility (`linearViewTabHidden`,
  `jiraViewTabHidden`).
- **GitHub**: automatically opens the GitHub repository from the project's origin
  remote, including in worktrees. No URL setup is needed. It appears when a GitHub
  repository is available and supports opening links in new Browser tabs just like
  Linear and Jira. Settings > Extensions controls visibility (`githubViewTabHidden`).
- **Sentry, Figma, Vercel, Supabase, GitHub Actions, PostHog, and Custom Website**:
  disabled by default. Enable the views you want in **Settings > Extensions**, then
  open one from the **+** menu and paste its home URL, just like Linear. Use any
  project page, design, dashboard, workflow, or filtered view; Custom Website can
  open any HTTP or HTTPS website. The saved home opens automatically for that
  project. Worktrees follow their parent unless you choose a different home, and
  previously used sites are offered when setting up another project. Right-click
  the view tab and choose **Modify home URL for…** to change it. Middle-click or
  Cmd-click (Ctrl-click on Windows/Linux) links to open background Browser tabs.
  GitHub Actions has its own chosen URL, separate from the automatic GitHub view.
  Visibility settings: `sentryViewTabHidden`, `figmaViewTabHidden`,
  `vercelViewTabHidden`, `supabaseViewTabHidden`, `githubActionsViewTabHidden`,
  `posthogViewTabHidden`, `customWebsiteViewTabHidden`. Homes: `projectWebsiteViews`.
- **Storybook**: the built-in component workshop appears in the view picker and
  **+** menu only when the project has Storybook. Press S in the picker to open it.
  Ghostex runs the project’s `build:storybook`, `build-storybook`, or
  `storybook:build` script, then serves the generated pages without keeping a Node
  server running. Install the project’s dependencies first. **Rebuild Storybook**
  refreshes the workshop after source changes; this static view has no live reload.
  **Annotate with Agentation** selects elements inside the story preview, just as
  in Browser. Build failures offer Retry and Command output. For a workspace with
  several Storybooks, open the desired package as a project or provide a root build
  script. Settings > Extensions controls visibility (`storybookViewTabHidden`).
- **Beads** (was Kanban): the project's Beads issues as a tree under their
  epics or as a board, backed by the `bd` CLI (see Beads view).
- **Automate**: scheduled and triggered agent runs (see Automations).
- **Files**: Markdown, HTML, and Excalidraw files from the project's docs
  folders, with a markdown editor and an annotation system that sends notes
  back to the agent. Select text in a Markdown file to comment on it, mark it
  Looks good, Clarify, or Needs tests, or mark it Remove this (the X button),
  and add a global comment from the header; typing over a selection replaces it,
  as in any editor. Unselect the text (or press Escape) to close the toolbar.
  Click a link in a Markdown file to follow it (a click on the link you are
  editing, with its `[text](target)` showing, places the caret; Cmd-click, or
  Ctrl-click on Windows and Linux, follows it there too). A web link opens where
  chat links open (Open links in, Settings > Browser), an email link
  in your mail app, and a link to a file (a path, a path relative to the open
  file, or a `file://` link, with or without a `#heading` or `:line`) opens that
  file in a new Files tab beside the current one, or shows its tab if it is
  already open, also when the file is outside the project; a path that is not
  there says so. Option-click (Alt-click on Windows and Linux) a link to a file
  to open it in your computer's default app for that file instead. A link that opens another app
  (such as `vscode://` or `ghostex://`) shows where it goes and asks "Open a
  link in another app?" first, with Cancel as the default.
  For a project on another computer, right-click a file and choose Download to
  save it to this computer's Downloads folder (a file already there keeps its
  copy; the new one gets a number). A small notice shows how far it is, with
  Cancel, then Show in Folder. Download is also in the open file's header menu,
  and on the page shown for a file Files can't open, such as a ZIP. Folders
  can't be downloaded, and hidden files only up to 12 MB.
  Right-click a text file and choose **Reference in Session** to put its text
  into the message box (or the terminal input) of the agent session you
  last clicked, in the sidebar or in Agents; nothing is sent until you send it.
  Hover a table to open it in a window or copy it as Markdown or CSV; a table
  wider than the pane wraps its cells to fit, and scrolls sideways with its
  scrollbar when it still cannot. In the comment box, Add (or Cmd+Enter, Ctrl+Enter
  on Windows and Linux) adds the note to the list; the same chord outside the
  box is Send. Send (or Cmd+Enter) delivers the new notes as
  numbered feedback with line numbers to the session last clicked in the
  sidebar for the active project: into its chat composer when the chat is
  showing, or into the agent's terminal when its input box is available. The
  Send button shows how many new notes are waiting next to its icon and looks
  disabled when there are no notes; its tooltip names the session they will
  land in. When no agent session is
  selected, the agent's input box is busy, or Ghostex cannot tell for that
  agent, the feedback is copied to the clipboard instead and a toast says so.
  Sending leaves Files on screen. Sent notes stay visible with a Sent mark;
  Send offers the new notes first and, once everything has been sent, sends
  all of them again. Send covers the open file's notes. Notes stay until you clear them with Clear. In a chat, Reply by Annotating in the ⋯ menu under an
  agent reply opens that reply in Files so
  it can be annotated the same way, with the feedback going back to that
  session. Folders appear as they load, and search fills in while
  Updating files is shown. Expand a folder to load it sooner; a loading or error
  marker means its contents have not been confirmed yet. Use Refresh in the Files
  sidebar menu to check for changes immediately. An open file follows changes
  made to it on disk: without unsaved edits it updates in place, with unsaved
  edits a notice offers Compare (the file's area then shows the diff from the
  copy on disk to your edits; Back to editing returns), Keep mine, or Take theirs
  (Save waits until you pick), and a file deleted on disk is marked Deleted until
  you save it again.
  Text and code files have a wrap button in the header that turns line wrapping
  on or off for every file, and the choice is remembered. CSV and TSV files
  open as a read-only table: click a column header to sort by it (click again to
  change the order), drag a column's edge to resize it, and click a cell and press
  Cmd+C (Ctrl+C on Windows and Linux) to copy it. The header's Raw button shows the
  file's text, which you can edit and save; a file with more than 50,000 rows shows
  its first 50,000 in the table. JSON files have Format and Minify buttons that
  re-space the file without changing its key order (an unsaved edit you can undo;
  .jsonc files don't get them, because their comments would be lost), and a Tree
  button that shows the file as a tree: fold objects and arrays, search keys and
  values, and hover a row to copy its path (such as $.scripts.build) or its value.
  Dockerfiles, PowerShell scripts and Terraform files are coloured, and so are
  .env, .gitignore, .ini and .jsonl files. A Jupyter notebook (.ipynb) opened from
  Quick Access or a link opens in the VS Code view, which shows its cells; opened from
  the files list it shows its JSON, with an Open in VS Code view button. The button at the sidebar's
  window edge hides the files list; the same button in the corner brings it
  back, and hovering that button peeks the list without pinning it. Hidden or pinned is remembered.
  Every file you open stays open, with its own unsaved changes and notes, and is
  shown as a row of tabs above the document (Open files show as: Tabs, the
  default; pick A list in Settings > Files & Links > Power User Flags to list them
  under Open Files, above the Project Docs tree instead): click a tab to show its file, close it with
  its × (a dot marks unsaved changes) or a middle click, right-click a tab for
  Close All, and use the + after the tabs to open another file. After clicking a
  tab, the arrow keys step between the files, Delete closes the shown one and
  Enter goes back to the document. When the Files
  view is narrower than 800px the list opens as a
  temporary drawer over the document and closes when you open a file, press
  Escape, or click outside it. Cmd+F, or Ctrl+F on Windows and Linux, opens the
  search: inside a Markdown, code or text file it shows Find and Replace with the
  caret ready (starting from the selected text), marking every match and moving
  through them with Enter and Shift+Enter, and anywhere else it reveals the files
  list and focuses its search. Escape closes the document search. In a Markdown,
  code or text file, Option+Up and Option+Down (Alt+Up and Alt+Down on Windows and
  Linux) move the current line, or every line the selection touches, up or down by
  one line, like VS Code; each press is one undo step, and a read-only file stays
  as it is. The filter
  button at the start of the files list's search box shows only HTML, Markdown,
  Excalidraw, image or video files: pick one or several types (All files shows
  everything again) and typing still narrows them by name. While a type is
  picked or a name is typed, the list groups the matches by folder: each folder
  is one row with its path and how many matches it holds, its files sit right
  under it however deep the folder is, and the folder they all share is named
  once above the list. Click a folder row to fold or unfold its files; it still
  takes drops and has the folder's right-click menu. To search the text of every file in the
  project, press Cmd+Shift+F (Ctrl+Shift+F on Windows and Linux) while Files has
  focus, or click the search button at the top of the files list: the sidebar
  turns into a Search view like VS Code's. Results appear as you type, grouped by
  file with a count of matches; the toggles in the box match case, whole words or
  a regular expression, and the … button adds "files to include" and "files to
  exclude" boxes (comma-separated patterns such as `*.ts, src`). Search skips
  what `.gitignore` ignores, dependency and build folders (node_modules, target,
  build, dist and the like), folders of copied-in outside code (`.dependencies`,
  `vendor`, `third_party` and similar), nested repositories inside dot-folders,
  binary files and files over 2 MB; turn off "Use Exclude Settings and Ignore
  Files" beside the exclude box to search those too, or name one of those folders
  in "files to include" to search just it. At most 10,000 results are shown. Click a
  result to open the file with the match highlighted (double-click to also move
  the cursor there), press Enter or F4 for the next result and Shift+F4 for the
  previous, hover a row and click × to drop it from the list, and press Escape to
  go back to the editor. The header switches between a list and a folder tree,
  folds or unfolds every file, runs the search again, clears it, or goes back to
  the files list; your search stays there for next time. With text selected in
  the editor, Cmd+Shift+F searches for it. Outside Files, Cmd+Shift+F still opens
  Quick Access > Sessions to search chats. To open an HTML, Markdown, or Excalidraw
  file in your web browser, use the open-in-browser button in the file's header
  or Open Externally at the top right of the view: HTML pages open as they are,
  Markdown opens as a formatted page, and drawings open in an Excalidraw editor
  that saves back to the file. The arrow beside the button, and Open With in a file's right-click
  menu, list your other browsers and the apps that open that kind of file (on
  Windows, also Choose another app for the system's Open with dialog). For a
  file on your own computer the first row is Show in Folder, which shows the
  file selected in File Explorer (Finder on a Mac).
  Browser links stop working when Ghostex restarts; open the file again for a new one.
  Settings > Files & Links > File opening decides where a file opens from Quick Access, a chat
  link, a terminal link or `ghostex open <file>`: one dropdown for HTML, SVG
  and PDF, one for Markdown and images, one for every other file (code and
  text). HTML, SVG and PDF open in a browser by default, the one Settings >
  Browser > Open links in picks, through a private link from the computer that
  has the file, so a page's scripts, styles and pictures load, and a chat on
  another computer opens the same way; pick Files or an app there to change it.
  The other two offer Files (the default), the built-in
  VS Code view, System App (the app your computer opens that file type with, on
  Windows, macOS and Linux), and the editor apps Ghostex knows (VS Code, Cursor, Zed, the
  JetBrains IDEs and the rest); an editor that is not installed on this computer
  is listed but cannot be picked. A remote session's file cannot reach this
  computer's apps, so System App opens it in VS Code instead. A chat file link can be a
  plain path, a `file://` URL or, on Windows, `C:/...`, `/C:/...` or
  `file:///C:/...`, on any drive; all of them open the same file. A relative path opens
  from the project folder, or else from the folder the agent is working in, even when it
  climbs out of the project (`../other/page.html`), and a shortened path (`.../docs/page.html`)
  opens the one file in the project that ends that way. If you had changed the old Markdown or
  Images setting, the Markdown and images dropdown reads As before and keeps those choices
  until you pick something else. Videos and audio keep their own Files or system
  app choice; AVIF pictures follow the Markdown and images dropdown, and fonts and
  SQLite databases the last. HEIC and JPEG XL pictures, and videos or audio
  Files cannot play, open in the system app. A
  file on this computer that Files cannot show as text (a binary file such as a
  zip or an Office file) opens in the system app instead; a remote
  project's binary file shows Files' "not previewed" notice.
  Files shows a PDF in the built-in browser's PDF viewer (zoom, search, page
  thumbnails, print) and an AVIF picture like any other picture. A font file
  (.ttf, .otf, .woff, .woff2) opens as a preview: its name, version and
  weights, sample text you can edit at several sizes, and a grid of its
  characters; nothing is installed. A SQLite database (.db, .sqlite, .sqlite3)
  opens read-only: pick a table or view on the left to page through its rows,
  or type a SELECT query and press Enter or Run; Back to table leaves the query.
  Files never writes to the database, and a query that runs longer than a few
  seconds is stopped. In a remote project these work too, with PDFs, pictures
  and fonts up to 12 MB.
  A picture taller than the view opens at the view's width (never larger than
  its real size) and scrolls down like a page; a wide or small picture fits
  whole. To zoom, pinch on a trackpad, hold Cmd (Ctrl on Windows and Linux)
  and turn the mouse wheel, or press Cmd+= and Cmd+- (Ctrl on Windows and
  Linux); Cmd+0 goes back to how the picture opened. Zooming keeps the spot
  under the pointer in place. Drag or scroll to move around, and double-click
  to switch between the opening size and the actual size. The buttons in the
  file's header do the same: zoom out, the current percentage, zoom in, Fit to
  width (tall pictures), Fit or Fit all for the whole picture, and 1:1 for the
  actual size. Clicking the picture, or the expand button at the end of those
  buttons, opens it in the chat's full-window picture viewer: click to zoom in
  steps, drag to pan, and Escape or a click beside the picture closes it. Every
  picture opens at its opening size; the zoom isn't kept for the next one.
  To make the text of a Markdown, text or code file bigger, press Cmd+= and
  Cmd+- (Ctrl on Windows and Linux) with the file open in Files; Cmd+0 goes
  back to 100%. Normally this steps UI Scale's Scale, so the sidebar,
  chats and terminals grow with it (see Appearance and app). With Scale areas
  separately on, it steps only Files zoom (%) (70% to 200%, 5% steps): every
  open file and the Changes diff change size together, the line numbers grow
  with the text, and the level is saved (`filesZoomPercent`). Browser pages
  keep their own zoom.
- **Terminal**: a command terminal in the view panel that works like the
  Commands pane, only on the right beside your sessions instead of below them.
  It has its own tab bar with a **+** for new terminals, Cmd+Shift+T for another
  tab and Cmd+D for a split while it has focus, drag to regroup or split, right-click
  a tab for Sleep and Close scopes, and Actions can run in it. A project has one
  Terminal view; opening it creates its first Command Terminal, closing its last
  tab closes the view, and its terminals keep running and come back when you
  reopen it. It does not replace the Commands pane: Cmd+J (Mac), Shift+Esc, F12 and the header's command
  terminal toggle still open that pane, and both can be open at once.

Related settings: `terminalViewWidthMode`, `webLinkOpenTarget`,
`browserFileOpenTarget`, `documentFileOpenTarget`, `otherFileOpenTarget`, `videoFileOpenTarget`,
`audioFileOpenTarget`, `docsOpenFilesAsTabs`, `filesZoomPercent`, the Auto Sleep rows
(`autoSleep*IdleMinutes`, `keepViewsLoaded`), the Search in Files hotkey (`searchProjectFiles`), and
Settings > Extensions.

## Sidebar

### The rail (the column of icons at the window's left)

The rail is a narrow column of icons at the window's left edge, left of the
sidebar. It stays when you hide the sidebar. By default six icons are in view:
Toggle sidebar, Search, Ghostex AI, Agents Hub, an arrow, and Settings at the
bottom. **To see the rest, click the arrow**: the other pinned icons open below it,
followed by ⋯ and a pin. They are GBots, All Automations, Remote screen (while another
computer is saved), Hermes, Autopilot, Claude, Grok Bot, Codex Web, Hermes Web and Freefall
(GBots and these last seven each only while the feature is on), Storage (while Storage is
installed) and Media Gen; **Docs** (the book), **Usage** (the line chart) and the account
usage switch open at the bottom, above Settings. In a short window, icons that don't fit
show in a second column beside the rail. The icons close again after you pick one, or
8 seconds after the pointer leaves the rail; click the arrow to close them sooner, or the
pin to keep them open until you click the arrow. A red dot on the arrow means one of the
icons behind it needs you. **To choose which icons stay in view** (`sidebarRailKept`),
right-click an icon and pick **Keep in rail** or **Tuck away**, or drag it above or below
the arrow (hold it on the arrow for a moment to open the rest first). The arrow
goes away when nothing is tucked away, and ⋯ is then always in view. An icon you pin
from ⋯, or that a new feature adds, starts out behind the arrow. **Autopilot** (the plane) shows
while any of your computers has an Autopilot chat: click it and the sidebar
lists only Autopilot's chats, one per computer, named by the computer; click
them to open them, and click Autopilot again (or a Space) to go back to your
projects. It gets a small red dot while one of those chats needs you. The rail is for agents, hubs and your own links:
its ⋯ menu lists unpinned items in labelled sections: General (Theme first, then the
others, such as Commands, Devices and Settings), Tools (**Extensions**, **Dev servers**
and **Resources**, each a panel beside ⋯), Agents, Extensions (app-wide ones) and Links
(your saved links). **Add link…** and **Add separator** are at the bottom, under Add. Until Storage is installed (where this computer has a scanner to install), ⋯ also has
**Storage** with Install beside it: click it to see what fills your disk. Theme opens the compact Floating Editor
right beside ⋯ (beside its own
icon when you pin Theme to the rail); drag it anywhere from there. The side panel views (Files, Changes, Browser, Project
Board, Dev servers, Resources, Extensions) are not on the rail, not even while
one is open, and Notifications is not either: the bell (off by default; turn it on in
Settings > Extensions) is in the sidebar's top bar. Views or a bell pinned by an earlier version come off the rail once.
⋯ lists only what is not on the rail: once you pin an item (or a link) it leaves
⋯, and a heading goes when everything under it is pinned. Point at a row and a
pin shows at its right: click it to put the item on the rail. Drag any pinned
icon, link or separator into any order in either the top group or the bottom
group of the rail (a straight horizontal drop line shows where it will land).
Right-click a pinned icon (its menu opens right beside it) to tuck it away or keep it
in the rail, add a separator below it or unpin it (a link's menu also has Edit… and Change icon…).
An unpinned item is back in ⋯. Right-click a separator to remove it.
A separator in the bottom group also offers **Move to top**.
Right-clicking empty space on the rail (or ⋯) lets you add a separator
to the top or bottom group or add a link. Clicking a
row you have not pinned opens it at once. When that row opens a page (Hermes,
Claude, Grok Bot, the Hubs or Voice Call), its icon shows on the rail under a
dashed line, in an outline, while it is open, then leaves when you go
elsewhere; Search and Commands just open. A pinned icon behind the arrow shows
under the dashed line in the same way while its page is open. Agents Hub and All Automations open across the
whole window like Claude and Grok Bot: the sidebar, the side panel and the
Commands pane step aside, and clicking the lit icon again (or showing the
sidebar, or opening a session) brings them back as they were. Agents Hub opened
from the sidebar menu or the command palette still opens in its own window. At
the rail's foot are **Docs**, which opens the Docs window (see "Docs" below), then **Usage**,
which opens the Usage window (right-click either to unpin it), and under it the account usage switch (once
an account is starred): one click pins or unpins the usage tiles at the bottom
of the sidebar, and pointing at it shows them there while they are not pinned
(they stay while you move onto them, and hide again when the pointer leaves).
The pinned tiles have no hide chevron above them; use the
rail's switch or right-click them for Hide account usage. The very last button
on the rail, under the usage switch, is the Settings gear, which opens Settings
like the ☰ menu's Settings row. It is on by default and always stays at the
bottom; right-click it for Tuck away or Unpin from rail, and pin it again from Settings in
⋯, where it shows only while unpinned.
Toggle sidebar is the rail's top button, above Search, whether the sidebar is
shown, hidden or sliding out (on Windows and Linux, and in full screen on
macOS), and the sidebar's top bar and the work area header have none. On macOS
outside full screen the window's red, yellow and green buttons take the rail's
top row instead and always stay in the window's corner, and Toggle sidebar and
the rail's icons sit one row lower. With the sidebar hidden, the rail's colour
reaches under the window buttons as a small tab and the work area's corner steps
around it; the sidebar or chat that slides out when you hover the rail starts at
the window's top, right beside the rail, and the window buttons stay visible and
clickable over it. The bell sits on the right of the sidebar's top bar, and in
the work area header while the sidebar is hidden. A thin line parts the rail
from the docked sidebar, from under the top row down (on macOS from under the
window buttons);
with the sidebar hidden the work area starts right at the rail's edge. While the sidebar is hidden, resting
the pointer on the rail for a moment slides out what hovering the window's left
edge does: the sidebar from the rail's top half, and the Agents Panel (your
chats) from its bottom half while an expanded view has folded it away; with the
Agents Panel on screen the whole rail slides out the sidebar. Move onto it to
use it, and it slides away when the pointer leaves both. A quick click on an icon opens only
that icon. Search, Hermes, Claude and Grok Bot are on the rail, not in the
sidebar's top row, the Spaces row or the work area header (the workspace tile
stays at the start of the Spaces row). The rail is the only sidebar layout:
the Classic layout without it is gone, and a Sidebar layout saved by an older
version is ignored. The pinned icons (`sidebarRailPins`) and which of them stay in view
are saved per computer. The web app shows the rail with the items a browser can
open (no Settings gear and no Theme row, since a browser page has neither
window); pinning, dragging and choosing which icons stay in view are on the computer only.

### The Inbox of every project

**Inbox**, right under **New session** in the sidebar (at the top of the sessions list on the phone),
shows what waits for you in every chat of every project, on all your connected computers. The pink
number counts only pings: questions, approvals, to-dos and Live pages that need an answer. Finished
work never adds to it.

Click it for the whole list, grouped by project in the sidebar's order: a project's pings first,
then its finished work under **N finished**. Answer right there: **Done**, **Allow** or **Deny** (with
the command it allows), **Choices** for a question, **Read** for finished work. For five seconds
**Undo** takes an answer back; it goes out even if you close Ghostex meanwhile. Click an item's title
to open it in its chat. On the phone, tap an item to open it, or hold it for its answers. A
coordinator's threads aren't listed on their own: what they need is in their coordinator's Inbox.

- **Catch up on every project**: the play button on the Inbox row, or **Catch up** at the top of the
  list. It opens each chat in turn and goes through its pings, then its finished work, one card at a
  time. Between two projects a card names the next one: **Go on**, or **Stop here** to leave the rest
  in the Inbox. Muted and unticked projects are left out. At the end you are back in the Inbox.
- **Mute a project**: its **⋯** (or a right-click; hold it on the phone) and **Mute project**. It leaves
  the list and the number until you press **Unmute** under **Muted projects** at the list's end.
- **Show only some projects**: **All projects** at the top right, then untick the others. Ghostex
  remembers it. Both choices are kept by the computer the project is on, so your other devices follow.
- What you snoozed is under **Snoozed** at the list's end, with **Bring back**.
- A computer that is offline is named at the top; what waits there comes back when it does. The web
  app lists only the computer it was opened from. A computer needs a Ghostex that has the Inbox.

### Project and Unified sidebars

There are two sidebars, picked in Settings > Sidebar > Sidebar
(`sidebarView`: `project`, the default, or `unified`) or with Switch to Unified
View / Switch to Project View in the sidebar menu's Sort & Filter. The Project sidebar,
described below, shows one Space at a time, project by project, with every
connected computer's projects in one list (see One list for every computer below).
The Unified sidebar shows every session from every machine, Space and project
in one list (only the active Space's while Spaces is on, see below): each session is a card with its project,
its status on the right as a coloured dot or icon (with a timer while it works;
no word is shown, a screen reader reads it), its title, and its branch (followed
by the computer's icon when more than one computer is in the sidebar),
pull request and agent. Under a project header the project line is left out, so
every card there is two lines. Turn on One-line cards (`unifiedOneLineCards`,
in Settings > Sidebar under the Sidebar switch while Unified is selected) to
show each session on one line instead: its agent icon, title and status or last
active time; pointing at a card still shows its project and branch. A project is named after its repository there, so the same
repository on this computer and a remote one is one project. Sessions are
ordered by when they last came back to you (started, sent a message, or a
finished turn), never by output while an agent works. For a list that stays
put, pick Alphabetical (by title) or Created (newest first) in Session order
(`unifiedSessionOrder`, in Settings under the Sidebar switch and in Sort &
Filter; the phone follows it once its app is updated, and an older phone app
keeps Recent activity): then a session keeps its place in its shelf when you
send it a message or it finishes. Under Alphabetical a title change still moves
it: your rename, or the title Ghostex gives a session after its first message
or takes from its terminal. The Moving and Parked shelves and the cards inside each project group
follow the same order. A session still changes shelf: with the Moving section
on, a working session goes to Moving until it stops, and with Unpark after
sending a message on, sending to a parked session takes it out of Parked; turn
off the Moving section for a list where working sessions stay put. Pinned sessions come
first, in the order you give them (drag a pinned card above or below another
pinned card of the same list or project group; the Project sidebar's Pinned
keeps the same order; on the phone, long-press a pinned session and use More ›
Move to Top, Move Up, Move Down or Move to Bottom; see Pinned order below), and above them a Drafts section holds every session nobody has sent a
message to yet (the pencil), newest first, until its first message is sent;
it opens on its own whenever a new session lands in it.
A coordinator's threads sit folded under its card (see Threads in the Unified
sidebar below).
Moving, Snoozed and Parked fold into shelves at the bottom. Moving holds
sessions whose agent works or still runs something in the background, while the
Moving section switch (`unifiedWorkingSection`, on by default, under the
Sidebar switch) is on; a session leaves it for the top of the list when it needs
you. Parked shows only while session parking is on. A snoozed or parked row
offers Unsnooze or Unpark when you hover it. The phone follows the same
Sidebar organization as your computers (Settings > Sync on a computer): Project
or Unified, Group by project, the Moving section, the project order and the rest
change on the phone when you change them on a computer, and its Settings >
Sessions (or Sort & Filter in its ⋯ menu) changes them on your
computers too. On the phone, hold a project group's header in the Unified list
for Move Up and Move Down (while Group sessions by tags is off). A computer without Sidebar organization sync keeps
what the phone had before. On the phone, Unified hides the computer tabs: Computers in the menu at the top
of the Sessions list picks a computer, adds one or opens Manage computers. A
computer that can't connect shows its name and the problem over the list, with
Reconnect and Remote Settings. Add project asks which computer when you have
several. On the phone, the pencil at the top of the Sessions list (New session,
next to the bell, in both the Unified and the Project layout) immediately
starts a one-click chat draft in the open session's project (or No project when
no session is open), using that project's remembered agent. Before you send the
first message, the setup bar above the message box lets you change the project,
computer or worktree, or toggle **No project** and **Coordinator**, and the model
pill at the bottom left picks the agent and model (an untouched draft is removed when you leave it). A project's
"+" and the "+" on a project in the filter open that project's agent menu
(New Coordinator…, its agents, Cloud Box where offered, and Terminal). When a
project sheet opens to pick where a new session starts, **New Chat** is its
first row: a chat in No project, on the computer its chip shows.

On the computer, both sidebars have a wide New session button in a row of its
own under the top row: a plus and New session, with its shortcut (Cmd+N) shown
while you point at it or it has the keyboard. The top row holds
Add project, the bell (off by default) and the menu (☰); on a very narrow sidebar Add project
leaves that row and becomes the menu's first row. The button is there with several computers, while bots are showing and
in the sidebar that slides in while the sidebar is hidden. Click it (or press
Cmd+N) to start a one-click chat draft with your last-used agent in the active
project (or No project when no project is open). Before you send the first
message, the setup bar above the message box lets you switch the project
(Option+O), computer (Option+M), folder or worktree or Cloud Box (Option+W) and
branch or box (Option+B), or toggle **No project** and **Coordinator** in place
while keeping what you typed; the model pill at the bottom left (Option+P, or
Option+A) switches the agent and model. Once
a message is sent the setup bar is gone and the chat stays in its project. To
open a Terminal, Coordinator, or Browser directly, use the sidebar's main menu
(☰) or a project header's chat menu.

**Settings > Sidebar** is where you choose how the sidebar looks and is laid out.
On the left a made-up sidebar (projects, a group and sessions) shows every setting
on the page: turn one on and its part grows in with a short highlight, turn one
off and it is outlined before it folds away, and the line under the preview names
what just changed; switching Project and Unified, grouping or the session order
rearranges its list. Point at a setting to outline the part it changes. The page
holds the Preset, the Sidebar choice (Project or Unified), Computers, the Unified
sidebar's Group sessions by tags, Group by project, One-line cards and Session
order, Hide projects without sessions, the Project sidebar's Session order and the
Spaces switch. Under Power User Flags (shown when Settings > Experience is
Advanced) are the Moving section, Group working sessions, Merge copies of the same
repository, the Active projects star, Space tint, Card details, Session links, bold
coordinator titles, the New session button rows, the unanswered question highlight
and the computer icon rows (with Hide sessions and projects from computers that
aren't connected). **New session button** (on by default) shows the wide
New session button; turn it off to start sessions from each project's header
instead, and Cmd+N (Ctrl+N on Windows and Linux) still starts one. **Always show
new session on headers** (off by default) keeps the new-session button on every
project and group header instead of only while you point at it. Settings:
`sidebarShowNewSessionButton`, `sidebarHeaderNewSessionAlwaysShown`,
`sidebarSettingsPreset`, `sidebarSessionLinks`, `showCoordinatorLinks`,
`sessionsBoldCoordinatorTitle`.

The Unified sidebar has its own hover strip (`unifiedSessionCardHoverButtons`):
by default Snooze, Park and Close always show on a hovered card and the chevron
brings out Tag and Sleep, and opening the chevron opens it on every card. Settings
shows the strip of the sidebar you are using, and the button beside it copies the
other sidebar's. Group by Project (`unifiedGroupByProject`, in Settings and Sort &
Filter) puts every machine's sessions of one repository under one header, with
that project's Working, Snoozed and Parked inside it; Drafts stay above the groups.
Drag a header to arrange the groups (while Group sessions by tags is off); the order is saved per repository across
machines, and a new project lands after the arranged ones, A to Z. The
chat-bubble split button on a hovered header starts a new chat draft in that
project (on the computer you last used for it), and its chevron opens the
project's chat menu (New chat, Terminal, Coordinator, Browser, Run in a Box,
agents, and Configure). A project's worktrees sit inside its header: right-click the header
(or use the ⋯ on the project in the filter) for Delete Worktree, which lists them,
or right-click a session in a worktree for its own Delete Worktree. Both open the
same Delete worktree dialog as the Project sidebar.
A project you hid in the Project sidebar leaves this
list and its filter too, until you turn on Show Hidden. In the More menu, Sort &
Filter offers Show Hidden, Group by Project, Group by tags and Moving
Section here (Moving Section only while grouping is off), and Collapse All folds
the project groups while Group by Project is on and Group sessions by tags is off.

Group sessions by tags (`groupSessionsByTags`, off by default, in Settings >
Sidebar and in Sort & Filter while the Unified sidebar is selected)
puts the Unified sidebar's sessions into groups across all your projects, in the
order of the Session Tags list: by default Needs you (an approval, a wait for
your input, or a finished turn whose handover ends with a Blocked or Needs you
section), Question, Error (a failed model change, a failed program, or stuck),
Finished (not yet read; any other finished turn), Working (a running turn or
background work) and Idle.
Each group has a coloured header with its symbol, name and number of cards;
groups are always open, and a group with no session has no header. A coordinator
stands in the group of its most urgent thread and counts once; its threads keep
their own marks. A finished result moves to Idle once you look at it on any
device, or to Working when the session still has background work running; a
session goes back to Working whenever its agent starts again. Drafts and Pinned stay above the groups and Snoozed and Parked below
them, also with Group by Project on; there is no Moving section while grouping
is on, and the Moving section setting keeps its value for when you turn grouping
off. Inside a group, sessions follow your Session order. With Group by Project
on, each group lists its sessions under their projects' headings, in your
project order; a hovered heading has the same chat-bubble split button as
a project header for a new chat there and its chevron for the project's chat
menu (on the phone, a "+" for a new session there, as on its project headers).
The headings don't fold or drag, so arrange projects with grouping off. Move a status entry or a tag
in Session Tags (on a computer, or on the phone) to change the order: the first
enabled entry that applies to a session sets its group, so moving Bug above the
status entries makes a Bug group first. A session no enabled entry applies to
stays in the list below the groups, without a header. Group headers can't be
dragged, and dragging a session never changes its tag or group.

The row at the top is a filter bar that shows each pick as a chip with its own X.
Chips that do not fit become a count that opens the menu; with nothing picked it
reads All sessions. The filter button narrows the list to projects, machines or
Spaces in a dropdown that scrolls when long. Type in it to find a Space or project
on any machine, or to search sessions: its first row, Search sessions for, makes
what you typed a chip that narrows the list by title, project, branch or machine.
The filter, open shelves and folded groups come back after a restart; search text
does not. A project row shows an X on its right while you hover it: click once
and it turns red, then click again to remove that project from the list on every
machine that has it; the "+" beside it starts a new chat draft in that
project without changing the filter. The project goes to Recent Projects, where Quick Access >
Projects reopens it; its sessions keep running out of sight until then. Picking
a project in Quick Access > Projects also filters to it. Above the filter,
clicking New session (or pressing Cmd+N) starts a new chat draft in the active
project (or in the filtered project when the filter is one project). When the new session's project is one the filter hides, that
project joins the filter as a chip, so you see the session and can drop the chip.
The session starts as a draft, and the setup bar above its message box lets you
change the project, computer, folder or worktree, branch, agent, model, No
project, or Coordinator before you send the first message.

With Spaces turned on, the Unified sidebar shows the Project sidebar's Space row
under its header, and both sidebars share one active Space: switching Space in
one is the same Space in the other. The list then holds only the sessions of
the active Space's projects, Drafts and the Working, Snoozed and Parked shelves
included, and a Space with no sessions says so. Spaces are shared by all your
connected computers, so every computer's sessions follow the active Space; with
Computers set to A tab each, sessions on your other computers stay in the list in
every Space under their computer's name. Switch Space by clicking it, swiping sideways over
the list, dragging sideways on an empty part of the list, or with the Go to
Space hotkeys (Ctrl+1 to 9 on a Mac), with the same slide as the Project sidebar. The filter
narrows inside the active Space: its Projects list holds that Space's projects,
and, with Computers set to A tab each, its Spaces list offers only other computers'
Spaces. A session you start, or a draft you move, in a project of another Space
switches to that Space so you see it. Turn Spaces off and the Unified list shows
every Space again.

**One list for every computer.** Unless Computers is set to A tab each (Settings >
Sidebar > Computers: One list / A tab each, `sidebarSeparateByMachine`,
One list by default), the Project sidebar has no machine tabs: every connected computer's
projects are in one list. A project on several computers (the same git remote,
else the same folder name), or cloned twice on one computer, is one entry with
the sessions of every copy mixed under it; a session on another computer shows
that computer's name, and the project's header names the computers it is on.
To keep two copies on one computer apart (say a folder copied to a new name),
turn off Merge copies of the same repository (Settings > Sidebar >
Power User Flags, `sidebarMergeRepositoryCopies`, on by default): each folder is then its own
project with only its own sessions, and a copy on another computer still joins
the one with its folder's name. The phone's project list follows the same
switch.
While another computer is in the list, every project header shows the icons of
the computers it is on, a project on just one computer too. Click a computer's
icon to hide that computer's sessions in that project (every section, Pinned
included); click it again to show them. A hidden computer's icon is dimmed, and
carries a status dot while one of the sessions it hides needs you. The choice is
kept per project and computer across restarts. This is desktop only for now.
No project is one group for every computer too, with no computer icons on its
header: its chats from every computer are listed together (one Pinned section),
each showing its computer's icon, and its New Chat starts on this computer.
To leave out computers that aren't connected, turn on Hide sessions and
projects from computers that aren't connected (Settings > Sidebar >
Power User Flags, `sidebarHideDisconnectedMachines`, off by default): such a computer's
sessions leave every project, and a project only it has is hidden, until it
reconnects. Off, its last sessions stay, faded. The Unified sidebar always
leaves a disconnected computer out. The phone follows this setting.
To put a project on a computer that doesn't have it yet, right-click it and
pick More > Clone on… and the computer: Ghostex clones its git remote into that
computer's usual projects folder (Settings > Projects > Global settings > Default
projects folder on this computer, the home folder on another one), using `<name>-2` and so on
when the folder name is taken, shows the clone in the header's jobs button, and
adds the project there. Computers that aren't connected are listed greyed, and
a project with no git remote can't be cloned this way.
Different folders of one repository (the repository itself and its subfolders,
like `monorepo` and `monorepo/trading`) are always separate projects, each in
its own Space, on one computer and across computers.
New Terminal, Create Agent and the project's ⋯ actions run on the computer a
session of that project last started on. Spaces and project groups are shared
by every connected computer: each keeps the same Spaces and groups, a project is
in the same Space on all of them, and a change made on any of them, on the
phone too, reaches the others; Delete Group removes a group (not its projects) from every computer. The
first time, Spaces with the same name on two computers become one and a message
says so, so name a Space the same on each computer to keep them together.
A computer that joins later takes the Spaces the others already share: its own
arrangement only fills in projects no other computer has filed. Taking a project
out of every Space takes it out on the others too. Another checkout of a
repository added to a computer joins the Space the repository is in, and taking
one of several checkouts out takes out only that one, on that computer.
Ghostex saves a copy of every computer's Spaces and groups first, in the
`backups` folder of its state folder. If Ghostex 11.0.0's sync moved every
folder of one repository into a single Space, the update puts them back once,
from that copy, unless you have rearranged them since. When one sync moves
three or more projects between Spaces at once (or puts them back like this), or
takes even one project out of its Space or group, Settings > Sync lists it under
Projects moved by sync, saying which projects went where, when, and for a
project taken out which computer did it. Set Computers to A tab each for a tab per
computer, each with its own list; the Spaces stay shared, each tab showing its
computer's projects of them.
Cards show the project's own icon when it has one, and right-clicking
any card opens that session's menu, as in the Project sidebar.

The sidebar lists projects and their sessions. Project headers carry the git
branch and diff stats and, on hover, a chat-bubble split button and a ⋯ button.
Clicking the chat-bubble button starts a new chat draft in that project with
its remembered agent. Clicking the chevron beside it opens the project's chat
menu: **New chat** (Cmd+N), **Terminal** (Cmd+Shift+T), **Coordinator**,
**Browser**, **Run in a Box** (when a box is ready), your configured agents
(with account picks for Claude and Codex), and **Configure**.
To choose the agent new chats start with, open Settings > Agents and pick it
under **Default agent** at the top (`defaultAgentId`, for example `ghostex
settings set defaultAgentId codex`). Every project where you haven't picked
another agent starts with it; until you choose one, they start with the agent
you picked last. Each project remembers the agent you last picked in it: when
some start another agent, the line under Default agent names them, and its Use
everywhere button makes them all follow the default. Default agent also runs
the prompts Ghostex writes for you, unless you set Agent for Ghostex's own
prompts (`defaultPromptAgentId`) to another one. First-run setup's star is the
same choice. To share one pick across a
Space, or use one pick for every project, change Settings > Agents > Remember
the agent you pick (`newSessionAgentScope`: `project`, `space` or `everywhere`).
The phone app remembers its own picks for each project's agent button the same
way and follows this setting of the computer it shows.
The ⋯ button, or a right-click on the project,
opens the project menu. Its top row has three buttons: Rename Project, Add
Worktree and New Terminal (on a sidebar too narrow for them, they show as
ordinary rows instead). Below them are Copy (Copy Path, Copy Remote
URL), Folders (extra folders), Organise (Project Group, Spaces, Move to Workspace) and Hide. More holds
History, Open Folder in the file manager, Create Linear Ticket… (or Create
GitHub Issue…, or Create Jira Issue…, which opens Jira's Create page), pinned Actions, Clone on…, Sleep Inactive, Full Reload and
Autopilot. Close Inactive and Close Project come last. A submenu with only one
row shows that row instead, so a project with no git remote shows Copy Path.
A worktree's menu is shorter: its header buttons (Create PR in place of Add
Worktree), Copy Path, Open Folder, Rename Worktree, Delete Worktree and Remove
Worktree.
A project's Sleep, Wake, Sleep Inactive and Close Inactive act on that
project's sessions only; its browser tabs are slept and closed from the tab
strip above the view, where they live.
Sleep Inactive and Close Inactive leave sessions with unanswered question cards
awake, for every agent, as well as sessions that are working, waiting for
approval or running a background shell. A session's More > Sleep Below
also skips unanswered question cards, approvals and background shells.
Click a project header (or the chevron beside it) or a group header to expand
or collapse it; rename a group from its right-click menu.
Sessions groups gather some of a project's sessions under a header of their
own, with a folder icon. They are off by default: turn on Allow subproject
session groups (Settings > Sidebar > Power User Flags) to get the menu rows below
(`allowSubprojectSessionGroups`). While it is off, a session already in a group
stays there, can still be dragged out, and its menu offers Remove from Group.
To make one, right-click a session and choose
More > Move to New Group (or New Sessions Group on the Move to Group
page): the new group's name opens for renaming with the default name
selected, so type a name and press Enter, or press Escape to keep it. Once
the project has a sessions group, the
session menu's More > Move to Group page lists the project's groups: pick
one to move the session there, or Remove from Group to put it back in the
project's own list. A group's right-click menu has Ungroup, which removes the
group and keeps its sessions open in the project's own list, and Close, which
reads "Are you sure?" after the first click and closes the group's sessions too
on the second. Dragging a session onto another of its project's groups,
or onto the project's list, does the same (its header, its rows, or a heading
such as the project's Sessions heading, even while that heading is collapsed;
a pinned session stays pinned), and dropping it in the empty space
at the bottom of the sidebar puts it in the last session group when that group
belongs to the session's project; the group that would take it lights up while
you drag. A session stays within its own project's groups. A project's session
groups sit indented under it with a guide line and hide while the project is
collapsed; the collapsed project still shows when one of their agents is
working or needs you. Collapse All in the More menu folds the projects and
leaves each session group open or closed as it was.
The session group commands need Ghostex 10.36 or later, and their edits are
made by the Ghostex app, so it has to be running on that computer.
From the command line, `ghostex session-groups` lists each project's session
groups with their ids; `create-session-group --project-id <id> [--title <name>]`,
`rename-session-group` and `delete-session-group` (like Close in a
group's menu, it closes the group's sessions, which then head History so you can
restore them) manage them, and `move-session-to-group <session> --group-id
<id>` and `remove-session-from-group <session>` move a session. `create-agent`
and `create-session --start` take `--group-id <id>` to start the new session in
a group, and `create-session --cwd <folder>` starts a terminal in another folder
while it stays in its project.
Close Project parks the project in Recent Projects (a remote machine's project
goes to that machine's Recent Projects, which Quick Access lists); when it held
the active session, Ghostex stays in the current Space and switches to an awake
session of the next project in the list. On the phone, long-press a project (in the
Unified list, hold a project group's header) and choose Close Project, then tap it
again to confirm. Recent Projects reopens it.
To change a project's name, choose Rename Project in its right-click menu and type the
new name, or run `ghostex rename-project` with `--project-id`, `--path` or
`--name` and the new name (`--computer <name>` renames a project on a connected
computer). Only the name changes: the folder on disk, the project's sessions,
history, groups, board and settings stay. Each computer keeps its own name for
a project, and the Unified sidebar shows the repository's name instead. A
worktree is renamed with Rename Worktree, which also renames its folder and
branch.
A project can cover several folders: its main folder, where its chats start,
and extra folders beside it (another repo the work also touches, a shared
library). Open the project's right-click menu and choose Folders › Add Folder…
to add one; Folders › lists every folder, where each extra folder has Make Main
Folder, Open Folder, Copy Path and Remove from Project (the folder on disk
stays). A project with extra folders shows a folder count chip after its name;
click it to show the folder rows under the header (right-click a row for its
menu) and click it again to hide them. Claude and Codex get each extra folder
as `--add-dir` (Gemini as `--include-directories`) and other agents can reach
them by their paths; chats that are running keep the folders they started with
until they restart. Changes and Commit cover the repos in every folder, and
Quick Access's Files search finds files in them. A worktree chat works in the
main folder only and still gets the extra folders as they are. Extra folders
are per computer, and the phone shows them and can make one the main folder or
remove it. From the command line: `ghostex project-folder add|remove|main
<folder> --project-id <id>` (`add` on this computer only), and `ghostex
projects` lists each project's extra folders.
To move or rename a project's folder on disk, run `ghostex move-project-folder`
with `--project-id`, `--path` or `--name` and the new full path (on the same
drive). Ghostex moves the folder and everything it keeps about it: the project,
its sessions (Claude and Codex pick their conversations up in the new folder),
its worktrees' git links, its board and its automations. It changes nothing and
says why while one of the project's sessions runs, while another program works
inside the folder or has files there open, while Ghostex's Files editor has
unsaved changes in it, when the folder holds Ghostex's own files or an agent's
settings, when the new path exists, is on another drive or is in or out of a
cloud-synced folder, and when the project has worktrees beside it and the
folder would leave their parent folder. Only one move runs at a time.
`--dry-run` lists what would change. If Ghostex or the computer stops in the
middle, the move is finished the next time Ghostex starts; `--resume` finishes
it now and `--abandon` forgets a move that can't be finished. It works on this
computer only, from the command line. Agents: move a project's folder only when
the user asked for that move, and run `--dry-run` first.
To remove a project for good (the folder on your computer stays), use Remove in
Settings > Projects or, from the command line, `ghostex remove-project` with
`--project-id`, `--path` or `--name`; a name two projects share fails and lists
them. Removing a project deletes its session records, so close its sessions first
(`ghostex close-session`) if they are still running.
Session rows show the agent icon, title, status, tags, and last-active time.
In Settings > Sidebar, open Power User Flags at the bottom of the page to find **Highlight unanswered
questions**. It adds a soft pink background to sessions with a detected unanswered
question, even while the agent keeps working. It is off by default and currently
supports Codex asynchronous questions (`highlightPendingQuestions`).
Ctrl+Tab and Ctrl+Shift+Tab (also Cmd+Shift+] and Cmd+Shift+[ on Mac) move to
the next or previous session shown in the sidebar, the same keys Chrome uses
to switch tabs. Sessions inside collapsed projects or sections, or hidden by a
project's Show less, are skipped. Sleeping sessions are included; turn on "Skip
sleeping sessions" (Settings > Hotkeys > Power User Flags) to jump over them. To switch tabs inside a split pane instead,
use Cmd+Alt+] and Cmd+Alt+[ (Ctrl+Alt+] and Ctrl+Alt+[ on Windows and Linux).
Shortcuts: `focusNextSession`, `focusPreviousSession`, `focusNextPaneTab`,
`focusPreviousPaneTab`; setting: `sidebarSessionCycleSkipsSleeping`.
Top chrome holds tag filters, Spaces, and the sidebar's menu (☰, the
three-lines button at the top of the sidebar): Sort & Filter and Collapse All;
then, under a New heading, Terminal, Coordinator and Browser; then Connect a Phone,
Connect a Computer, Import Chats... (in the desktop app) and Keep Awake (on macOS, unless
hidden in Power settings); then, between lines, Join Discord and Send Bug / Feedback with AI; then, in
the desktop app, the Ghostex submenu (New Window, Check
for Updates, Restart Ghostex and the Quit rows); and Settings as the last row
(there is no Settings gear at the bottom of the sidebar). Add Project is
the folder button in the sidebar's top row; it is the menu's first row only while the
sidebar is too narrow for that button. On another computer's tab the menu also
has Edit Machine. The menu leaves out what the rail already
opens, pinned or under its ⋯: Commands, Agents Hub, All Automations, Ask Ghostex
AI, Extensions, Dev servers and Resources (use their rail icons, or the rail's ⋯).
**Links in the rail menu** (desktop app). **Add link…** in
the rail's ⋯ menu (not in the sidebar's ☰ menu) saves any web page there, such
as a local dashboard. The address can be a full address or just a host and port:
`localhost:8317` opens `http://localhost:8317/`, and a name without a port such
as `example.com` opens over https. The name is optional; without one the row
shows the host. You can keep the site's own icon (the default) or pick an app
icon from the searchable icon grid in the Add/Edit link dialog or from a pinned
link's right-click **Change icon…** menu. Clicking a link opens its page in the
sessions column's place, the way Grok Bot opens, under the side panel Browser's
own toolbar, which stays on top: Back, Forward, Reload, Home (the link's own
address), the address (type another and press Enter to go there), Open
Externally, Annotate (the pen), Profile (the links' own profile, or one of the
Browser's profiles), the ⋯ menu (which has History, Page Size for the phone and
tablet preview, and Toggle DevTools), and Close. Each row
shows its chosen icon or the site's icon once the page has been opened, and its
⋯ (or a right-click) has Edit…, Change icon…, Pin to rail (or Unpin from rail)
and Remove. A link also pins to the rail like any rail item from the pin button
on its row in the rail's ⋯ menu, and then leaves that menu until you unpin it. A pinned link shows its chosen icon or the
site's icon (the globe until the page has been opened) with its name as the
tooltip, opens its page on a click, drags into any order among the other pins,
and its right-click menu has Edit…, Change icon…, Add separator and Unpin from
rail. Choose **Add separator** in the rail's ⋯ menu to add a divider to the
top group. Right-click empty rail space or ⋯ to add a divider to either group,
or right-click a pinned icon to add one below it. Drag separators like icons
to reorder them or move them between groups. Right-click a separator and
choose **Remove** to remove it. Separators are saved in the rail
order (`sep:<id>` in `sidebarRailPins`, with `slot:bottom` marking bottom-group
entries when any are present). Removing a link removes its pin. Links belong to no project,
and they and their pins stay on this computer: they are in no Sync category,
since an address like `localhost` means something else on another machine
(`customLinks`, `sidebarRailPins` with `link:<id>`, `sep:<id>` and optional
`slot:bottom` entries). On
the phone, ☰ › Links keeps its own list of saved links (with Copy links from a
computer).
**Group working sessions** (in the More menu's Sort & Filter page, and in
Settings > Sidebar; both switch the same setting, off by default) moves each
project's sessions into a Working section under that project while their agent
works. The section is collapsed by default (click its heading to open it) and
its heading shows the count. A session goes back to Sessions on its own when
its agent stops. The session you have open, and a working session with an
unanswered question (pink), stay in Sessions. Pinned, draft, parked and snoozed
sessions keep their own sections (`groupWorkingSessions`).

**Session order** in the Project sidebar (More menu > Sort & Filter, and
Settings > Sidebar while the Project sidebar is selected, `projectSessionOrder`)
sets how the Working and Sessions sections are sorted. Manual, the default,
keeps the order you drag sessions into (one on another computer too): a new
session goes to the top of its project when you send its first message, however
it was made (the + button, a hotkey, an agent, the CLI or the phone), and after
that only dragging moves it, not later messages, finishing or opening it.
Switching to Manual starts from the order the list shows at that moment.
Recent activity moves a session up when it needs you, starts working or you
send it a message. Alphabetical (by title) and Created (newest first) keep a
session in its place when it works, finishes or you open it. With Group working
sessions on, a session still moves between Working and Sessions when it starts
or stops working; the order within each section stays fixed. Pinned, Drafts,
Parked and Snoozed sessions are not affected. The phone's project list follows
the same order, and you can change it from the phone too (its Settings >
Sessions, or Sort & Filter in its Ghostex menu), which changes it on your
computers. A computer with an older Ghostex keeps recent activity, and the phone
says to update it.

**Hide projects without sessions** (same two places; Sort & Filter calls it Hide empty projects; off by default,
`sidebarHideProjectsWithoutSessions`) leaves projects with no session in any state
out of the Project sidebar. The open project always stays, and a Show all projects
row at the end of the list brings the rest back in their places until you press it
again. A project whose sessions run in its worktrees (or in a merged copy of the
repository) counts as having sessions. The phone follows the same switch, synced
with your computers: Hide Projects Without Sessions in its computer menu (hold
the title), in Sort & Filter in its ⋯ menu and in its Settings >
Sessions changes it on your computers too. On the same Sort & Filter page, while Session Tags is on, its last row,
Show only tagged, opens the tag filters (Favorite, the status tags, your other
tags and No tag); the row is ticked while one of them filters the list. The
phone's Sort & Filter has the same Show only tagged row, and its screen ends
with Clear filter while a tag filters the list. When nothing matches, the list
says "No sessions tagged X. Right-click a session > Tag As" with a Clear filter
button.

Workspaces keep different parts of your work apart, for example one per company
you work for and a Personal one. Workspaces is a beta built-in
extension, off by default: turn it on with its switch in Settings > Extensions >
Staff picks (or the Beta tab). It also
brings the team backend (see Git and worktrees); Issues Workflow works without it.
While it is off there is no workspace button, every window shows every project,
the project menu has no Move to Workspace, and the `ghostex workspace`, `team`
and `slack` commands say it is turned off; your workspaces, their Linear keys
and team connections are kept and come back when you turn it on (`workspacesHidden`).
Each workspace has its own projects, Spaces,
Linear API key, Claude account and Browser sign-ins (cookies), and a window
shows one workspace at a time. Every install starts with one workspace,
Personal, holding all your projects and Spaces. Once you have two or more, the
workspace tile is the first tile of the Spaces row (after your computers, if you
have several), drawn as the workspace's plain icon matching the neighbouring Space
icons. Workspace
icons are their own set (home, briefcase, building, user, users, coffee, camera and
more), never a Space icon; pick each workspace's icon and colour in Settings >
Workspaces (Personal starts as a person, a Work workspace as a briefcase). Click
the tile to switch this window to your other workspace in one click (with more
than two, it goes back to the one this window showed last; hover it to see where
it goes and its hotkey). With Spaces turned off the tile still shows, in a row
of its own. Ctrl+Option+1 to 9 (Alt+Shift+1 to 9
on Windows and Linux) go to the first to ninth workspace of the menu (Go to
Workspace in Settings > Hotkeys). If another window already shows that workspace, that
window comes forward instead. Right-click the tile for the workspace menu: pick any
workspace (each row shows its icon and hotkey), open Workspace settings, or make a New workspace.
Screen readers and automation open the same menu with the tile's Show menu
action (AXShowMenu on macOS, VoiceOver's VO-Shift-M). In the menu, a
workspace that no window shows yet has a new-window button at the right end of
its row, which opens it in a new window. With a single workspace nothing is
shown; make another in Settings > Workspaces. Switching back to a workspace returns
to where this window was in it: the same Space, and the session this window last
had open there (or the project it had open with no session, else the workspace's
first project, or nothing if it is empty). It also puts to sleep the open views of projects outside
it; their tabs stay and reload when you come back (with Keep views loaded on,
nothing is put to sleep). To move a project,
right-click it and choose Organise > Move to Workspace; its sessions and worktrees go with
it, and it leaves its group and Spaces and shows under Other in the new
workspace. A project you add with Add Project (or clone from it) joins the
workspace of the window you are in, also on a remote machine; a worktree joins
its project's workspace;
a project added from the command line (`ghostex add-project`) goes to Personal
unless you pass `--workspace <name>`. Opening a folder in Ghostex from your
computer (or a terminal there) adds a new folder to the window's workspace, but
a folder that is already a project stays in its own workspace and opens there,
in a window already showing that workspace or by switching the window to it.
The Ghostex project that holds Help chats shows in every workspace. A Space you
create joins the window's workspace too. A remote machine's tab shows in one
workspace of this computer, Personal until you right-click the tab and choose
Move to Workspace. To place one of its projects in another workspace, right-click
the project and choose Organise > Move to Workspace: it shows there, and the machine's tab
shows in every workspace that holds one of its projects. This placement is this
computer's own; on the remote machine the project keeps its workspace there. On the
phone, when a computer has two or more workspaces, the one its Sessions list shows is
the first tile of the Space row, with the same icon on its colour: tap it to
switch to the other workspace, or touch and hold it to choose which of that
computer's workspaces the list shows. The phone remembers the choice, a session opened from a
notification, the session search or Search Prompts switches the list to that
session's workspace, and a project added from the phone joins the workspace it
shows. Settings >
Workspaces names each workspace, sets its color, makes it Work or Personal
(a Work workspace can share a team backend), picks its **Primary
tracker** (Linear, GitHub or Jira), and sets its
Linear API key, its Jira sign-in and the Claude account its agents use (an account you pick when you start a
session still wins, and the project header's chat menu marks the
workspace's account as Default); Sign out of all sites clears that workspace's Browser sign-ins, and
Delete moves its projects and Spaces to Personal. From the command line:
`ghostex workspace list`, `ghostex workspace create <name> [--kind work|personal]`,
`ghostex workspace rename <workspace> <new name>`,
`ghostex workspace move-project <project> <workspace>` and
`ghostex workspace delete <workspace>` (a workspace or project can be named by
its name or id; a project also by its folder).
Spaces group projects or groups together; they are not saved filters, and a
filter cannot be saved as a Space. Spaces starts off on new installs, and
resetting the setting turns it off. Existing profiles keep their previous
setting. Turn it on in Settings > Sidebar. The
Active projects star and Space tint are under Power User Flags on the same page.
Choose what switching Spaces does in Settings > Sessions > Power User Flags. While Spaces is off,
the sidebar has no Space row or Space menus, the Space settings are
hidden, and a view limited to some Spaces shows everywhere; your Spaces are
kept and come back when you turn it on (`sidebarSpacesEnabled`). Spaces follow the
machine: a remote machine shows its own Spaces when Spaces is turned on on that
machine, and the switch in Settings turns Spaces on or off for this computer
only. The Unified sidebar shows the same Space row and follows the same active
Space as the Project sidebar (see Sidebar). Create one with the "Create space" button
that fills the Space row while you have none, by right-clicking the Other
button or a Space icon and choosing New Space, or from the More menu when
Spaces overflow. To switch to the next or previous Space, swipe sideways over
the sidebar list with the trackpad, or drag sideways with the mouse on an
empty part of the list (below the last project or between projects).
Each Space has a name, an icon and a colour; change them with Edit Space in the
Space's right-click menu. The Icon dropdown there picks what its tile shows: Icon
(one from the list), Color only (the tile filled with its colour), Uploaded logo
(a picture, such as a company logo: press Upload logo, paste a picture or screenshot,
or drop an image file on the dialog) or First project's icon. First project's icon
follows whichever project is first in that Space (hidden projects don't count)
and hides project icons in that Space's list, so the same icon isn't shown twice;
when the first project has no icon, the Space shows its own icon, colour or logo. Switching back brings back your icon or
logo. The phone follows the choice too. The selected Space's colour tints the sidebar, the top of the window and
the selected rows (not for a grey Space); turn that off with Tint the app with
the Space's colour in Settings > Sidebar (`sidebarSpaceTint`).
To jump straight to a Space, press Ctrl+1 to 9 on a Mac (Cmd+Option+Shift+1 to 9
still works there too) or Ctrl+Alt+1 to 9 on Windows and Linux, for the
first to ninth Space in the order the Space row shows them; rebind them under
Go to Space 1-9 in Settings > Hotkeys.
**Active projects** is the star at the start of the Space row, before your
Spaces. Click it to see, in one list, the projects you are working on from
every Space and every connected computer: any project with a session working,
waiting on you or still running something, or that you used in the last 8
hours. The list keeps your Spaces' order and each Space's own project order,
and each project shows all its sessions as in its own Space. A project leaves
the list as soon as neither is true; the project of the session open now always
stays. Click a session to open it without switching Spaces. In the Unified
sidebar the star shows only those projects' sessions. Its status dots count
what works and waits there. It is on by default: right-click the star and
choose Remove Active projects to hide it, and turn it back on with Show
the Active projects star in the Spaces bar in Settings > Sidebar > Power User Flags (`sidebarActiveProjects`).
The Go to Space hotkeys count your Spaces, not the star.
On the phone, a star chip leads the Space row above the Sessions list and lists
the active projects of every connected computer; long-press it to remove it.
In the phone's Unified list, pick Active projects in the filter.
A project added with Add Project (from its button right of Search at the top of
the sidebar, from the sidebar's menu while the sidebar is too narrow for that
button, from the "Add Project"
button that an empty project list or empty Space shows, or by right-clicking
the empty sidebar area) joins the Space that is open at the time and appears at
the top of it; add a project while Other is selected to leave it out of every
Space. A project made with New project goes where its form says (see
below).
Grouping never moves a project out of its Space: a group made with Organise >
Project Group > New Group joins the Space its project is in, and a project taken out
of a group (Remove from Group, Delete Group, or dragging it out) stays in that
group's Space. Adding a project to an existing group in another Space moves it
to that group's Space, and the sidebar switches there with the project focused.
A sessions group made with a session's Move to New Group shows in the
project's Space.
Add Project is a folder picker. The sidebar on the left lists Suggested (Git
repositories on that computer that are not in Ghostex yet), Home, the computer's
disks (drive letters and WSL distros on Windows, the startup disk and connected
volumes on a Mac, `/` and what is mounted under `/mnt`, `/media` and
`/run/media` on Linux), Desktop, Documents and Downloads, Project folders (your
Default projects folder, the usual folders like `~/dev`, `~/code` or
`~/Developer` that exist, and folders holding several Git repositories), Pinned
folders, projects other coding apps on that computer opened (Found in other
apps), Recent folders and your Computers. Pick a computer there (or with the
computer button at the bottom left) to browse its folders. The folders open in
columns: click a folder to open it beside the last one; the panel on the right
shows the folder you picked (its Git branch and language, and whether it is
already in Ghostex) with Pin to sidebar. The path field at the top is the one
place the picked folder is shown: type or paste a path there (Tab completes a
folder name, Up and Down move through the folders, Enter opens one), or paste a
repository to clone it. Add project adds the picked folder (Open project when it
is already a project; Create & Add when the typed folder does not exist yet).
New folder makes a folder in the open folder and picks it. A folder inside a Git
repository offers to add the repository instead. Back, Forward and Up (Cmd+[,
Cmd+] and Cmd+Up on a Mac, Alt+Left, Alt+Right and Alt+Up elsewhere) move
around, and Cmd+Shift+N (Ctrl+Shift+N) makes a folder. Without a Default
projects folder the picker opens in your home folder (on a computer running
native Windows (PowerShell) at its list of drives). You can paste a Windows
drive or UNC path when the selected computer runs native Windows, even from a
Linux or macOS client. On a Mac, a folder in Documents, Desktop or Downloads
makes macOS ask once to let "Ghostex Server" read it: that is Ghostex's own
background service, and Add Project says so before macOS asks. Allow it, or
your agents can't work in that folder (System Settings > Privacy & Security >
Files and Folders changes it later).
To start a brand-new project, open Add Project and press New project.
Type the project's name; the rows under it show what happens, and each can be
changed before you press Enter (or Create): Folder is where the project's
folder is made, Space and Group are where it goes in the sidebar, and Start is
what opens in it (your default agent, another agent, Terminal or Nothing).
Space and Group start where you are: the Space open in the sidebar and the
project group of the selected project. A project put in a group joins that
group's Spaces. Start remembers what you picked last. If the name is already a
project there, Create opens that project instead. Open another folder on the
left to make the project there.
The folder is made in Settings > Projects > Global settings > Default projects folder
(`defaultProjectsFolder`, for example `~/dev`). With that setting blank, Add
Project suggests the folder that holds the selected project's folder (else
`~/dev`), lets you pick any other, and saves the folder your first new project
is made in as the setting. The picker on this computer starts in that folder
too. A sessions group (Move to New
Group) only sorts sessions inside a project and never makes a folder; use New
project when the work needs its own folder, and Organise > Project Group >
New Group to group projects together.
Right-click a Space icon for its menu: Manage (Edit Space, New Space, Hide
Space) and Sleep. Hide Space takes a Space off the Spaces row (its projects stay
in it and don't move to Other). It reaches your other computers when they sync
Spaces, and phones once they have the update that knows about it (older phones
still show the Space). Turn on Show Hidden in the sidebar menu's Sort & Filter to
see hidden Spaces, dimmed, and choose Unhide Space on one to bring it back.
Opening a session whose project is in a hidden Space turns Show Hidden on.
Each workspace has its own Spaces: a Space made in a workspace shows only there,
with its projects from every computer. Sleep Inactive sleeps only the Space's
sessions that are awake but neither working nor waiting on you; unanswered question cards, approvals and
background shells keep a session awake. Sessions stay where they are, asleep,
and wake when you open them; the row is greyed out when it has nothing to sleep.
The Other button offers the same rows for projects that are in no Space.
Space icons keep their normal glyph and show amber working-session and blue
attention-session counts in extra-bold text near the bottom of each icon, including
the selected Space.
Switching to a Space brings back what you last had open there: the session you
last used in that Space, in the view its project was in (Agents, Code, Browser,
Beads, Automate, or Files). If that session was closed, the one before it is
used; a Space you have never used opens its first project. Choose "Don't switch
projects" to make a Space switch change only the sidebar filter
(`sidebarSpaceSwitchBehavior`). "Switch Space when opening a session from another Space"
(`sidebarSpaceFollowActiveSession`, on by default) switches the selected Space
to the one that owns a session you open from outside it, for example through
Back/Forward, a notification, or the Sessions search; otherwise
the Space row only marks that Space with a dot.
Switching projects by any route keeps the project's last view, its own width for the
split between sessions and the view, and whether the view panel was open.
Clicking a session opens it in the Agents Panel, which is always on screen, so it
never closes the view you are looking at.
Leaving a project (by switching Spaces or projects) does not close what you had
open there: the terminals, chats, and view page that were on screen stay running
in the background for the "Keep the last project running for" number of minutes
(Settings > Power & Sleep, in Power User Flags at the bottom of the page;
`projectSwitchKeepAliveMinutes`, default 10, 0 to 60), so switching back is
instant. Set it to 0 to release them as soon as you leave. The page each other
Space opens on is the exception: it stays loaded for as long as that Space opens
on it, so swiping to a Space always shows its web page instantly. To keep every
side panel view you opened in a project loaded, not only the one on screen, until
its Auto Sleep time instead of these minutes (Auto Sleep Off keeps them), turn on
Settings > Power & Sleep > Auto Sleep > Keep views loaded (`keepViewsLoaded`).
Sleep on the project or its Space still releases them, it uses more memory,
and terminals and chats keep the minutes above. VS Code still reloads when you
switch VS Code between computers, including when you switch back.
Starting a new chat from New session or a project header's chat menu keeps your
current view open, including Code, Browser, Beads, Automate, and Files. Select
Agents when you want to open the new agent there. An agent whose CLI isn't
installed on that computer doesn't start: a notice names it ("Codex isn't
installed") with Install Codex, which installs it and then opens the chat, and
Pick another agent, which opens Settings > Agents. First-run setup makes the
agent you pick your default and turns it on, so a new chat starts on it.
Opening a view puts it beside your sessions rather than over them: the whole grid of
terminal panes and chats stays on the left, the view takes the right half, and a
divider separates them. Drag the divider to change the balance and double-click it to
put it back; each project remembers its own. Your agents keep running and stay exactly
where they are while you open, change and close views.

- Width: the sidebar sits on the left; drag the divider to resize,
  double-click it to restore the width set in Settings > Size & Zoom > Power User Flags
  (`sidebarDefaultWidthPx`). Cmd+B collapses it.
- Reveal active session: the hollow-circle header button expands its section and scrolls
  the active session into view with 50px of space from the top or bottom edge
  (below any pinned headers, where scrolling allows), then blinks its outline
  twice: pale blue in light mode and white in dark mode. Active sessions also have a slightly
  stronger background and border in light mode.
- Pane memory: each project remembers whether its Commands pane is open or minimized,
  and opening, closing or switching a view never changes it. The sidebar keeps one
  state everywhere by default; "Remember sidebar per view" (`sidebarVisibilityMemory`,
  a Power User Flag; its values stay `shared` and `perView`) can instead remember it once for a window with no view open and once for
  a window with one open, and then a project switch that hides it leaves it
  floating while you hover it. While collapsed, hovering the window's left 10px (an
  invisible hover zone over whatever is there) floats the sidebar back over your work, and it slides away when you
  move off it; the slide runs at the sidebar's Animations speed (Settings >
  Window & Layout > Panels > Animations, which also sets Fold speed, `sidebarCollapseAnimationDurationMs`, in the page's Power User Flags; Off for no animation), whatever the
  system's Reduce Motion setting says. If you have also expanded a view to fill the window, that edge
  splits in two: hovering the top half floats the sidebar and the bottom half
  floats the Agents Panel, so you can glance at your agents without
  leaving the view. With the sidebar open and a view expanded, hover the sidebar's
  left edge, click a session, or start a new agent, and the Agents Panel floats
  to the right of the sidebar. It is always 520px wide and takes your typing right
  away. This works on macOS, Windows and Linux. On a Mac the floating sidebar runs
  the window's full height: from the window's top, beside the rail, with the window
  buttons showing through it, and in full screen as a card inside the work area's
  frame.
- Panel animations: showing or hiding the sidebar, the side panel, the Agents Panel
  and the bottom or right command pane slides it open or closed; the side panel and a
  right-docked pane slide in from the window's right edge, and the command pane's
  terminals fade in as it finishes opening. Animations (Settings > Window & Layout > Panels, a page Settings shows when Experience is
  Advanced) sets the speed: Off, Slow, Normal (the default) or Fast. With Reduce Motion turned on in your computer's
  settings, panels always open and close instantly (`panelAnimationSpeed`).
- Pane width: agent panes have a minimum resize width of 388px, and so does the
  Agents Panel when a view is open beside it. In the desktop app, an open Code,
  Browser, Beads, Automate, or Files view has a minimum width of 455px.
- Presets: Settings > Sidebar > Preset switches groups of card
  details at once; the Card details row below it shows the individual parts.
- Delayed Send and Close After Done are Staff pick extensions, both off by
  default for everyone (Settings > Extensions > Staff picks,
  `delayedSendEnabled`, `closeAfterDoneEnabled`). While one is off, nothing
  offers it: no menu row, hover button, hotkey, Settings row or tip, here, in a
  browser and on the phone, and `ghostex delayed-send` or
  `ghostex close-after-done` says which Staff pick to turn on. A message
  already scheduled still goes out and a session already set to close still
  closes; its countdown stays on its card, with Postpone By and Disable Delayed
  Send, or Close After Done to turn it off.
- Timed Delayed Send (with Delayed Send on): open **Delayed Send** from an agent's right-click menu
  under **More**. Session Automations opens with **When all agents finish**
  selected. Choose **After a delay** for hours and minutes, or
  **Specific time** for a future date and time, then **Save changes**.
  Specific time is available in Session Automations on desktop, web, and mobile.
  It uses the local time of the device where you set it, calculates the remaining
  wait when you save, and uses the same timed send.
  For an active timed send, right-click the agent and choose **Postpone By**, then
  **10 Minutes**, **30 Minutes**, **1 Hour**, **2 Hours**, or **5 Hours** to add
  that duration to its existing send time. The same submenu has **Edit Delayed Send**
  to reopen its settings and **Disable Delayed Send** to cancel the pending send.
- Project icons: Ghostex finds favicons in the project and, inside one git repo
  (a monorepo), in its app folders. A folder of separate repos never borrows
  one of their icons.
  Projects without artwork show a square with the first letter of their name.
  Your home folder always shows a house and a drive (C:\, /, a mounted disk)
  always shows a drive, never an icon from an app inside it; an icon you set
  yourself still wins. Toggle them in Settings > Sidebar (`showProjectIcons`).
- Session cards: agent icon, last-active time, git stats, colored
  icons, and rename-on-double-click are all toggles.
- Session hover buttons (click to toggle, drag to reorder), under Sessions >
  Power User Flags (at the bottom of the page), is a strip
  of icons: Rename, Pin, Note, Snooze, Close After Done, Tag, Park, Sleep,
  Close, and a chevron. Click an icon to turn that hover button on or off;
  drag icons to reorder them. Buttons to the right of the chevron always show
  at the right end of a hovered session card; buttons to its left stay hidden
  until the chevron is clicked, which reveals them on every card in that
  project until the chevron (now pointing right) is clicked again. Each
  project remembers its choice across restarts. Turning the chevron off shows
  every enabled button at once. By default only Close is shown on hover.
  Hover an icon on a card to see its name; buttons flip
  to the reverse action on an active row (Unpin, Wake, Unsnooze, Unpark,
  Cancel Close After Done). The enabled buttons also stay in the
  session's right-click menu (Note and its hover button show only while
  Session notes is on in Settings > Extensions, and Close After Done only while
  its Staff pick is on). Close is the
  exception: while it is on the card it is never in the menu, and turning it
  off puts Close back as the menu's last row. Hover buttons also in context
  menu (on by default) controls the rest; turn it off and every enabled
  button leaves the menu (and its More submenu).
- Session menus: a session's right-click menu in the sidebar, the chat box's
  ⋯ (More actions) and the phone's long-press, chat ⋯ and terminal ⋯ menus are
  one list with one name per action. It starts with a row of icon tiles
  (Rename, then the place's own: Pin and Popout in the sidebar, Files and
  Links and Side Chat in the chat box), then the place's own rows (Snooze and
  Park in the sidebar; the chat box's folded controls, View and Stop Reading in
  a chat), then Coordinator, Mark Thread Done, Copy and Tag As. **More** holds
  Sleep, Fork, Bring Back to Parent, Full Reload, Switch Account, Delayed Send and Note, then Close
  After Done, Export, Link to, Branches, Make Coordinator and
  Postpone By, then the place's rarer rows (Move to Group, Sleep Below and
  Close Below in the sidebar; Stash Prompt, Skills, Context window and Options
  in the chat box). Close is last. A row shows only where it applies, such as
  Coordinator on a coordinator and Mark Thread Done on a thread, and Delayed
  Send and Close After Done only while their Staff picks are on. View 1st
  Message and Focus are gone from the menus, and Generate Title is a command
  palette command, Session: Generate Title, which names the focused session
  from its recent prompts.
  Both rows live in Sessions > Power User Flags. Settings:
  `sessionCardHoverButtons` (a list of `{ id, enabled }` with ids `rename`,
  `pin`, `note`, `snooze`, `closeAfterDone`, `tag`, `park`, `sleep`,
  `close`, `chevron`) and `showSessionCardHoverButtonsInContextMenu`.
  Session tooltips (Sidebar > Power User Flags, on by default)
  controls the tooltip that shows a session's full name when you rest the pointer
  on its row in the sidebar; turn it off to show none. Other sidebar tooltips stay.
  Setting: `showSidebarSessionTooltips`.
- Long projects: every project always lists all of its sessions; there is
  no Show all row or Compact mode. Collapse a section heading (Pinned, Drafts,
  Working, Sessions, Parked, Snoozed) to tuck its rows away. The sidebar is the only
  scroller, and a project's header stays pinned at the top while you scroll
  through its rows.
- Drag a session onto another section of its project (its heading or any row
  in it) to move it there: Pinned pins it, Sessions unpins and unparks it, and
  Parked parks it. Dropped between two pinned sessions, it is pinned right
  there; dropped on the Pinned heading, it goes to the end of Pinned. Sessions
  and Parked keep their own order, so the drop line shows where the session
  will sit in them. Only sections already shown can be dropped onto;
  dragging never adds a heading or moves the list.
- Pinned order (`pinnedSessionOrder`, Settings > Sessions >
  Power User Flags, and in both sidebars' Sort & Filter menu under Pinned order):
  Manual (drag to rearrange), the default, keeps pinned sessions
  in the order you drag them into. Drag a pinned session above or below
  another one in Pinned, also a worktree's session listed in its project or
  another computer's in a project on several computers; the Unified
  sidebar's pinned cards keep the same order. Most recently updated (Last updated in the menu) puts the
  pinned session that came back to you last (started, sent a message, or
  finished a turn) first and turns dragging them off. The phone follows the
  computer's choice.
- Sidebar section headings (Pinned, Sessions, Drafts, Parked, and
  Snoozed) show an orange dot when a session is working, a blue dot when
  a session is done, a pink dot when an agent is waiting for an answer, and a
  red dot when an agent is stuck waiting for your approval, including rows
  hidden by a collapsed heading. A collapsed project, a collapsed collection, a
  Space button and a computer's tile show the same red for those sessions. Unanswered question
  cards count as questions for every agent, alongside Ghostex forms and pages with questions.
  They use pink instead of blue; multiple dots appear when multiple states are
  present, including orange and pink when an agent keeps working after asking. Collapsed
  headings show their session count at the right edge and a muted gray hollow
  circle after the status dots when they contain the active session. The circle
  disappears when expanded without moving the other dots. Hovering gives the
  header a subtle square background and replaces the dots with a chevron.
  Click anywhere across the heading row, including the empty space to its
  right, to animate the section closed or open. Sessions keep their full size
  and spacing while the section reveals or clips the list. The animation follows the
  Animations row (Settings > Window & Layout > Panels; Fold speed in the page's Power User Flags
  sets it on its own) and reduced-motion preferences. Related setting:
  `sidebarCollapseAnimationDurationMs`.
- A red dot on a session usually means its agent is stuck waiting for your
  approval (a permission prompt such as "Run shell command? Yes / No"). It wins
  over every other dot, hovering the session says "Waiting for your approval",
  the notifications list names what waits when the agent reported the approval
  itself, and its coordinator's crew icon turns red. An approval Ghostex only
  reads off the agent's screen (some agents, and OMP for a tool used from an eval
  cell, report none) shows the red dot once Ghostex has read that screen; outside
  a coordinator's thread it adds no notification. Answer the prompt in the
  session's chat or terminal and the dot goes away. `ghostex sessions` lists such
  a session as "waiting for approval".
  An answer from the chat goes only to the prompt its card showed: if the agent
  moved on to another prompt before your answer arrived (or while Ghostex was
  reconnecting), the card says the prompt changed and shows the new one instead.
- If an agent's terminal ends unexpectedly while the agent is running (a crash, or
  something on the computer ending it), Ghostex starts the agent again within seconds on
  the same conversation and account, up to 3 times in 10 minutes. A coordinator's thread
  is told to carry on and its coordinator hears about it; any other session that was
  working gets a notification that its last task was cut off. Sessions you or Auto Sleep
  closed or put to sleep, and everything during a quit, are left alone. When the restarts
  don't hold, the session gets a red dot and a notification: open it to start it again.
- After the computer shuts down or restarts, a coordinator's chat shows a card listing its
  worker threads that were working at the time (each has a red dot saying "Stopped when
  Ghostex closed"); threads that had finished stay idle and are not listed. Continue wakes
  each one and tells it to pick up where it stopped, and Not now leaves them be. Tick a
  thread to compact it before it continues, which saves usage; threads at or above Compact
  chats above start ticked. Tick Automatically continue next time (or turn on Settings >
  Coordinators > Continue worker threads after Ghostex closes) and worker threads continue by
  themselves after the next restart. With Resume sessions after a restart on, they also
  continue by themselves. Related settings: `coordinatorContinueWorkersAfterRestart`,
  `resumeSessionsAfterRestart`, `claudeIdleCompactAbove`.
- A red dot on a session can also mean a model, effort or mode change you picked in the
  chat could not be applied: the agent refused it, or it kept failing for 30
  seconds. Messages you send after it still go to the agent, on the model it runs
  now. Hover the session to read why, then pick a model again in the chat's model
  menu (the same one, or another) to try the change again; once it applies, the
  dot clears. Once Ghostex has stopped retrying the change, the session's chat
  also shows a "Model change failed" row in the list above the chat box; click it
  for the agent's diagnostic, including the model and thinking level you picked.
  Pick model opens the model menu.
- A red dot on a working session can also mean it is not moving: it has shown
  no new output (no new chat row and no change on its screen) for 8 minutes, so
  it may be stuck on a hung command. Hovering it says "Not moving", Ghostex adds
  a notification and plays its own not-moving sound (silent when Agent finished
  sound is Off), and the dot clears as soon as the session shows output again.
  A long build or test whose output is still coming does not count, and neither
  does an OMP, Claude or Codex session on this computer waiting on its subagents
  while one of them still writes new chat rows that this computer records (a
  subagent that has stopped too, or whose progress only shows on its screen, lets
  the dot come); a coordinator's thread on another computer is judged by its own
  output only. A
  coordinator's thread is nudged first ("Still working?") and its coordinator is
  told so it can heal it, so a thread gets the dot only 8 minutes after that
  nudge; its board card shows a red "Not moving" chip too. While this computer
  is offline (or the agent's API does not answer) the 8 minutes stop: nothing is
  nudged, reported or marked not moving, and the clock starts again once the
  network is back. A local coordinator thread or GBot chat can run
  `ghostex wait --for 2h "PR 42 checks" -- gh pr checks 42 --watch` in a
  background tool. Its quiet reminders pause while that child runs, for up
  to 8 hours. The chat row and `ghostex gbots problem list` show the reason
  and deadline. The tool gets the exit status. New input, Stop,
  `ghostex wait cancel`, loss of supervision or expiry ends the wait and
  stops the watcher. Real alerts and requests for approval still appear.
  A "not moving" or "idle" report that waited in the
  coordinator's queue (for example while its input box could not be read) is
  dropped instead of delivered late when the thread has since moved on,
  finished, or been closed or marked done. The queue checks waiting reports from
  time to time and checks a "not moving" report once more right before
  delivering it ("idle" reports are checked only periodically while waiting).
  Reports about a thread on another computer are not checked.
- A new session goes straight into Drafts, below Pinned and above Sessions,
  and stays there until its first message is sent or its agent starts
  working, whether it is empty or holds unsent text. Drafts starts collapsed,
  but it opens on its own whenever a new session lands there (New session,
  Cmd+N, a project header's chat button or menu, or one made
  elsewhere), and a session you start in this window is selected and scrolled
  into view. If you collapse Drafts again it stays collapsed until the next new session.
  Choose Pin to move a draft into Pinned without sending or changing its
  text; Unpin returns it to Drafts. Sending its first message moves an
  unpinned draft to Sessions; pinned drafts stay in Pinned. No setting is
  required.
- Parking is enabled by default. Right-click a session and choose Park, or
  select several sessions and choose Park Selected, to move them into the
  collapsible Parked section at the bottom. Use Unpark or Unpark Selected to
  bring them back. On mobile, long-press a session and choose Park or Unpark;
  each project has its own Parked section, which starts collapsed. Parked
  sessions are always ordered from most recently active to oldest on desktop,
  mobile, and web, including when ordinary sessions use manual sorting.
  Mobile parking needs a connected computer with the `ghostex park-session
<selector> true|false --json` command. Parking puts the session to sleep unless you turn off Sleep session when
  parking (on by default). Ask for a tag when parking or snoozing (off by
  default) makes Park and Snooze open the Tag As menu: pick a tag to tag and
  park in one step, or the No Tag Change row at the top to park as is.
  Closing that menu without choosing does not park. Unpark after sending a
  message (on by default) moves a parked or snoozed session back out of its
  section as soon as you send it a message from chat or type a prompt into
  its terminal; Codex only notices chat sends. Enable session parking is in
  Settings > Sessions, the other three under Power User Flags there: `enableSessionParking`,
  `sleepSessionWhenParking`, `showTagMenuWhenParking`,
  `unparkAfterSendingMessage`. Right-click the Parked header to Sleep All or
  Close All of its sessions.
- Ghostex also parks sessions by itself: after 7 idle days (Park idle sessions
  after, Never to 30 days, `autoParkIdleSessions`), and when the session's
  pull request merges (`autoParkWhenPullRequestMerges`, on by default, under
  Power User Flags). Both are in Settings > Sessions. A parked session is never
  deleted: it waits under Parked.
- Snooze puts a session away for a while: right-click it and choose
  Snooze (or use the Snooze hover button), then pick 1 Hour, 1 Day, Indefinite
  or Custom…. Every Snooze menu in Ghostex has these four. Indefinite keeps it
  snoozed until you bring it back yourself. Custom… takes a number of minutes,
  hours, days or weeks, or a date and time, and says when it comes back before
  you confirm (Enter snoozes, Escape goes back; the phone shows its date and
  time wheels, up to about half a year ahead). The session moves into a
  collapsible Snoozed section below Parked and is put to sleep. When the time
  passes it returns to its usual place, still asleep until you open it.
  Unsnooze brings it back early. Snooze needs no setting; it is always
  available.
- With Computers set to A tab each, each computer is an icon tile at the start of
  the row under New session, before the Spaces, showing that computer's icon,
  with a spinner while it connects and its status dots on the tile. The
  picked computer is filled like a picked Space. Hover a
  tile for its name and state, with the reason when it couldn't connect;
  right-click it for its menu, and click a computer that isn't connected to
  connect it. When the row is too narrow, the computers fold into one button
  that lists them.
- Every computer goes by its icon and its own name, the one you're on too:
  Ghostex never calls it "This computer" (the where pill's card, Session
  details, Run on, menus, usage cards and Settings all name it).
- Turn on Mark the computer you're on (Settings > Sidebar > Power User Flags,
  `markComputerYouAreOn`, off by default) to give the computer you're on a small
  faint dot under its icon, like the macOS Dock's, while another computer in the
  sidebar is connected. The dot shows wherever that icon shows: its computer
  tile (and the folded computers button), its session rows and Unified cards, a project's header, the chat's where pill and its
  card, Session details and its row in Settings > Devices. A computer that is
  offline or can't be reached doesn't count, and with one computer nothing is
  marked; the phone marks nothing.
- Every computer has an icon. While more than one computer is in the
  sidebar, every session row ends with its computer's icon, this computer's
  sessions included (a Unified card shows it after the branch), and a
  project's header shows the icons of the computers that have it. Hover a row
  or a project's name for the computer's full name. Pick an icon (a laptop, a
  desktop, a server, a cloud, a house, a rocket and more) in Settings > Devices
  under the row titled with the computer's name for the computer you're on, and in a saved computer's dialog under
  Computers this machine connects to for that one (it must be connected).
  The icon is kept on that computer, so your phone and your other computers
  show the same one: the phone draws it on the computer's tab and, while more
  than one computer is connected, on every session. Until you pick one, a laptop shows a laptop and other
  computers a desktop (a computer whose kind Ghostex can't tell shows its
  Windows, Apple or Ubuntu mark).

Related settings: everything under Settings > Sidebar and Sessions > Sidebar, `interfaceScalePercent`
and `agentManagerZoomPercent` (the sidebar's size, Settings > Size & Zoom), `sidebarSpacesEnabled`,
`sidebarSpaceSwitchBehavior`, `sidebarSpaceFollowActiveSession`.

## Commands pane

The Commands pane holds command terminals below the workspace, or on its right
when Commands pane side (Settings > Window & Layout > Panels, shown when Settings > Experience is Advanced) is set to Right. Open it with Cmd+J (Mac), Shift+Esc or F12; Settings > Hotkeys can
change the first two (Open Commands Panel and its Second Key). The **Terminal** view
(see Views) is the same kind of terminal opened as a tab of the view panel
instead; it has its own tabs and does not affect the Commands pane. Auto-minimize Commands
pane is on by default: after you move focus elsewhere and leave the pointer
outside the pane for 1 minute, it minimizes while commands keep running.
Focusing, hovering, selecting text, scrolling, or resizing keeps it open and
restarts the countdown. Background command output does not restart it.
In Settings > Terminal, in Power User Flags at the bottom of the page, Auto-minimize
Commands pane is one select: Off, 15 seconds, 30 seconds, 1 minute, 2 minutes, or 5 minutes. When auto-minimize
is enabled, the Keep open button appears beside the minimize chevron. It shows
an open lock when off and a highlighted closed lock when on. Keep open pauses
auto-minimize for the current project, useful for watching logs. Click
it again to allow auto-minimize, or manually minimize to clear Keep open.
Keep open survives project switches but resets when the app restarts.
Middle-click a tab to close it, or middle-click an empty spot in the tab bar to
close all of that bar's terminals at once.
Related settings: `commandsPanelAutoMinimize`,
`commandsPanelAutoMinimizeDelaySeconds` (Settings > Terminal), `commandsPanelSide`
(Settings > Window & Layout > Panels), `commandsPanelDefaultHeightPx` (Settings > Size & Zoom >
Panel sizes).

## Sessions

A session is one terminal pane. Sessions persist across app restarts (zmx keeps
the process alive) and are restored with the agent's resume command. From the
sidebar or `ghostex`, a session can be focused, renamed, pinned, tagged,
slept and woken (`ghostex sleep|wake <selector>`), forked, closed, or moved
between panes and groups. Selecting a session shows it in the focused pane;
dragging its row onto a pane's edge opens it in a new split beside that pane.

Tagging is the Session Tags built-in extension, off by default (Settings >
Extensions > Staff picks, `sessionTagsEnabled`); it stays on for anyone who
already used tags. While it is off there is no Tag As, no tag prompt when
parking or snoozing, no tag icon on a card, no Show only tagged in the
sidebar's Sort & Filter menu, no All tags filter in Quick Access and no Session Tags
section in Settings, on the computer and the phone; the tags you set are kept.
Favorites keep working: a session's menu has Add to Favorites (or Remove from
Favorites) in Tag As's place, and a favourite keeps its star.
`ghostex tag-session` still works while it is off.

With Session Tags on, a session carries one tag at a time, chosen from the
Tag As menu (right-click the session): the built-in Priority, Progress, and
Type tags, plus any custom tags you define. Custom tags are created in one
place, Settings > Sessions > Session Tags: choose Add tag, then give
it a name, an icon from the shared icon list, and a color from the preset list.
New Tag at the bottom of the Tag As menu opens that same place with the form
ready. Custom tags then appear in the same drag list as the built-in ones: drag
to reorder, use the switch or eye to hide them from menus and filters, and the
trash button to delete one (sessions that carried it become untagged). While
Group sessions by tags is on (Unified sidebar), the list also starts with six
status entries, Needs you, Question, Error, Finished (not yet read), Working and
Idle, each marked Status: they follow what each agent is doing, are never offered
in Tag As or the tag filters, and can't be deleted; move them among your tags to
change the order of the groups, by dragging a handle or clicking it for Move Up,
Move Down and Move to top. On the phone, Settings > Sessions > Session
Tags reorders the same list (drag a handle or tap it); adding, renaming and
deleting tags stays on the computer. The tags themselves are stored and chosen
exactly as before. The mobile app shows the same tags. `ghostex tag-session <selector> <tag>` accepts a
custom tag by name. Claude, Codex and OpenCode name their own sessions; Ghostex
syncs those names without running a first-prompt title job or blocking terminal
input. If Claude or Codex has not named a session about a minute after a
prompt, Ghostex names it in the background with the Background model,
without blocking typing, and the agent's own name replaces it if the agent names
the session later.
Pi uses the Background model for first-prompt names. OMP names its own
sessions once a prompt says enough to name, and Ghostex syncs that name; renaming
an OMP session from Ghostex sends OMP's own `/rename <name>`, which OMP keeps.
An OpenCode session takes the name OpenCode holds for it, including a name it
gained after the session opened, such as one written through OpenCode's API.
Manual Generate Name and `/rename` in chat remain available for Claude and Codex.
In the Rename dialog, a name of up to 70 characters renames directly. Paste
longer text, or leave the box empty, and Generate name turns that text (or,
when empty, the session's recent prompts) into a short name in the box, which
you can still edit before pressing Rename. It uses the Background model
(`sessionTitleGenerationAgent`); the dialog's "Set it in settings" link opens it.
Antigravity is not offered as the Background model,
since `agy -p` would run outside a chat on your Google account; a saved
Antigravity pick uses Claude.
The Background model (formerly Quick tasks model / Title Generation Agent) is the small,
fast model Ghostex uses for automatic and on-demand background jobs. It has its own
Settings > Background model page (under Agents, visible on every Experience level, and
on the phone app) with a Mode switcher (Auto, Pick model, Off) and a separate model picker
matching a new chat: pick any supported agent (Claude, Codex, Grok Build, Pi, Empryo), any
of its models and any effort, or turn on Custom background command under Power User Flags. Session & coordinator naming,
Generate Name, Git commit messages, Catch Me Up, untitled board items, GBot memory
reflection and script extensions (`ctx.ai.quick`) run on that model and effort; with no
model picked each agent uses a fast default (Haiku 5.5 low, GPT 6 Luna low). Claude and
Codex run these jobs without your MCP servers, tools and skills, so they stay quick and
small; your own API endpoint or provider still applies. Untitled
board items get a task-style name ("Fix login timeout"), not a chat title. A saved Cursor
pick uses Claude. Empryo always uses its own default model. Picking a big model (Opus,
Fable, a Pro or Sol model) or a high effort shows a hint under the row, since Catch Me Up
reads up to ~10,000 tokens a click and GBot memory reflection runs automatically.
If the chosen agent is switched off or not installed on a computer, Ghostex automatically
falls back to the next enabled and installed supported agent so background jobs keep
working across machines. Use the Test button to verify the model right away, check the
quiet daily activity line under the row for run count and any recent error, or toggle
individual jobs (Auto-name sessions & coordinators, Name untitled board items, GBot
memory reflection, Git commit messages) without turning off on-demand Generate name or
Catch Me Up. Picking Off stops everything at once. Settings:
`sessionTitleGenerationAgent`, `sessionTitleGenerationModel`,
`sessionTitleGenerationEffort`, `customSessionTitleGenerationCommand`,
`backgroundModelAutoNameSessions`, `backgroundModelNameBoardItems`,
`backgroundModelGbotMemory`, `backgroundModelCommitMessages`.
In a Hermes chat, `/rename <name>` is sent as Hermes' own `/title <name>`.
A renamed agent session shows its new name right away, on the computer and the
phone, while the agent saves it. If the agent has not taken the name within 8
seconds, the old name comes back with a short shake; open Rename again and the
name you tried is already filled in, so you can send it again.
Renaming an Empryo session from Ghostex (the Rename dialog or `ghostex rename-command`)
types Empryo's own `/tab rename <name>`, so Empryo keeps the name too, and the
Rename dialog's Generate Name can name an Empryo session from its recent messages.
ZCode sessions rename from the sidebar and `ghostex rename-command` too: the name
is saved in ZCode's own session store once its session row exists (after the
first prompt), and ZCode's automatic naming will not replace it. Before that,
the rename is saved only in Ghostex and ZCode's later automatic naming may
replace it.
Sending `/clear` in a Claude Code or Codex Native chat on the computer does not
clear at once: a line on top of the chat box says "Your next message starts a
fresh session" with Keep this session to take it back. Your next message clears
the conversation first and then goes, under a New session divider. If the clear
fails, the message comes back to the box with the reason.
`ghostex clear-command <session>` starts a Claude Code or Codex session's
conversation over in the same session (it types the agent's own `/clear`, in
Native and Terminal-based chats alike), so
the session keeps its name, place in the sidebar and ref, and it prints the new
conversation id; the old conversation stays on disk. Codex, and a session it had
to wake first, show their new conversation only once they get their next
message, so for those it answers "sent, not confirmed yet" with exit code 2
instead of waiting in vain (exit 1 still means it was not cleared). It is refused,
with nothing typed, while the session works, waits on you (a permission prompt, a
question, a Needs you to-do), has queued messages or unsent text in its input box.
You and any agent on this computer can clear any session (an agent not its own),
and each clear is in the activity log (Settings > Permissions) with who did it. A
message one agent sends another is still never run as a command.
`ghostex compact-command <session>` compacts a Claude Code or Codex session's
conversation the same way (it types the agent's own `/compact`), then waits for the
compaction to finish and prints the size the conversation had before; the
compaction ends quietly, with no finished notice. It has the same refusals and the
same callers as `clear-command`, and each compaction is in the activity log.
Fork (More in a session's right-click menu or its chat box's ⋯ menu) opens the new
session beside the original and switches to it. It starts as
`Fork: <original name>` and saves that name through the agent's own rename
command so it survives reopening the conversation.
Fork works for Claude, Codex, Pi, Empryo, GitHub Copilot, Grok Build and Muse Code sessions,
and for OpenCode and Antigravity in Native chats. OMP has
no fork of its own outside a running session, so Fork is not offered for OMP. Empryo has
no command-line fork, so Ghostex copies the Empryo conversation up to its last
finished reply under a new id and opens that copy; fork an Empryo session once a
turn has finished. The copy gets its own copies of Empryo's checkpoints, so undo
works in the fork, and deleting or closing either session leaves the other's
checkpoints alone. Copilot has no command-line fork either, so Ghostex copies the
Copilot conversation under a new id and resumes the copy.
Fork from here, in the ⋯ menu under one of your messages or under the agent's
last reply of a turn (a long press on the message on the phone), makes the
same kind of fork, but its conversation ends at that message: everything after
it is left out, and the original session carries on untouched. It works for
every agent: Claude Code cuts its own history at that message, and every other
agent starts a new chat of the same agent in the same folder seeded with the
recent prompts and replies up to that message, linked in Branches. From a
terminal: `ghostex fork-session <selector> --message-id <id>`, with the id
`ghostex read-session-chat <selector> --json` shows for the message.
A forked chat shows a "Forked from <chat>" line where the fork happened (at the
top when it was forked before any message); click or tap the chat's name to open
the chat it came from. Once a conversation has forks, **Branches** (in the chat
box's ⋯ menu) lists every session that shares the earlier history, including the
thread you forked away from, and switches to the one you pick; a stopped branch
is resumed when you open it. On a forked session, **Bring back to parent** in
Branches (or **Bring Back to Parent** in the session's **More** menu) sends only
the fork's new turns back into the parent conversation, waking a stopped parent
first, and repeats send only turns added since the last Bring back:
`ghostex bring-back-fork <selector> --json`. With another computer connected, the page's "Editing settings for" picker
names it and says to change its background model in Settings on that computer
(or turn on Settings > Sync > Agent defaults).

- Sleeping frees RAM; Auto Sleep does it for Terminal-based agent chats after idle minutes
  (Native chats manage themselves, see below). Auto Sleep runs
  on the computer that hosts the sessions, so it keeps working while the app
  window is closed, and it never sleeps a session a Ghostex window or the phone
  app is showing, or one waiting for your approval or for your answer to a question
  card, form or page. While Autopilot covers a chat that said it waits on a background job, the chat
  stays awake until Autopilot has told it to carry on.
  Web pages sleep the same way: a browser tab in
  any project, or a Files, website or extension view, that has been off screen
  for its Browser sleeps after or Project sleeps after time closes to free its memory and
  reloads when you select it again. Tabs playing sound, tabs where you typed
  text you have not sent, and the page another Space opens on stay awake. The side panel
  also keeps only the view on screen and the two you used last awake; with more views open,
  the oldest one sleeps, unless it is VS Code, Browser, Files, Beads or Automate with its
  Auto Sleep Off: Off keeps that view's state (its page, or Code's terminals) in exchange for
  more memory. Keep views
  loaded (`keepViewsLoaded`) lifts that limit for every view, website and extension views
  included, and keeps the views of projects you leave loaded too. When the
  Code view sleeps, its editor restarts: open files and unsaved changes come back, but its
  terminals start fresh. Resources (in
  the rail's ⋯ menu) shows real memory use (shared memory counted once) across
  temp files, builds, apps and agents, with one-click buttons on the rows: Clean
  safe files (/tmp, on Linux RAM tmpfs), Stop build, Restart agent, Sleep and Close. The
  moon at its top is Sleep idle, and its ⋯ menu holds Sort (Heaviest first or By
  project), Ask an agent…, Snooze alerts 2h (while memory is tight) and Refresh.
  Sleeping sidebar sessions keep their normal title color and show a dimmer
  last-active time on the right; turn on Settings > Sidebar > Power User Flags > Dim sleeping
  sessions to fade the whole row instead (`dimSleepingSessions`). Dim inactive projects
  (`dimInactiveProjects`, next to it, off by default) fades the header of a project whose
  sessions are all asleep or closed, none working and none waiting on you (a project with no
  sessions counts too) on the computer's sidebar; hovering it brings it back, and the project
  holding the focused session never dims. The phone does not dim projects. Use `ghostex sleep|wake <selector>` to
  sleep or wake a session.
- A sleeping session wakes when you ask for it. Clicking its row in the
  sidebar wakes it. Selecting its tab, opening its project, or
  coming back to a project after restarting Ghostex shows a small bar with
  its name and a Resume button instead; click anywhere in the pane or press a key to
  wake the session. With
  Keep sleeping tabs asleep until clicked turned off, those wake right away
  (`clickToWakeSleepingSessions`). To stop a sidebar click from waking a
  sleeping session, set Settings > Sessions > Sleeping Sessions > Selecting a
  sleeping session to Shows Resume: the click then opens the session with its Resume button, and it
  wakes only when you click the pane or press a key
  (`wakeSleepingSessionsOnSelect`).
- Native chats have no Sleep in their menus (Resources can still put one to sleep). Ghostex stops the agent of an idle Native chat by itself to free
  its memory: after 10 minutes with nothing to do, or 30 minutes while a Ghostex window or the
  phone shows it (2 and 10 minutes when the Mac is low on memory). A chat with a turn running, a
  question or permission card, a queued or delayed message, a coordinator's active threads, or a
  switch between Native and Terminal in progress is left running. So is one whose agent still has
  background work: a background command, monitor or subagent (Claude Code), a background command
  (Codex), a background job (Pi and OMP), or for any agent a tool call of its last turn that has
  not finished; this keeps it running for at most 4 hours after its last activity, so work that
  never reports its end does not hold it forever. Nothing marks a stopped chat: it looks like any idle chat, opening it shows its
  conversation without starting the agent, and the agent starts again with its conversation
  when you send it a message (also from the phone or `ghostex agents send`). Side chats, fork
  branches, Beads and the session popup also show it as idle, never asleep. The Auto Sleep
  settings, Sleep menu items and bulk Sleep, Wake and Sleep Inactive actions apply to
  Terminal-based chats only. In `ghostex sessions --json` a stopped Native chat still reads
  `sleep`, so `ghostex wake` and coordinator tools work as before.
- Drag pinned sessions to reorder them within their project. Rows stay in place
  while an icon-and-title ghost follows just below and right of the pointer; the
  insertion line marks where the session moves when you drop it, and no line
  means the drop would change nothing. Projects and project groups show the same
  line where they will land, after an open project's whole list of sessions.
- Recent Sessions (Cmd+P) opens Quick Access to jump between sessions,
  Cmd+Option+Shift+O opens it on recent projects, and Cmd+O on Files.
  Its five tabs are Commands, Projects, Sessions, Saved Prompts and Files; they
  sit at the bottom left of the window and Cmd+1 through Cmd+5 switch between
  them (Cmd+5 means Files only while Quick Access is open; elsewhere it still
  focuses session 5). Files searches the files of every project in the sidebar,
  the current project first, with a few of the best matches from each other
  project: type part of a name or path, and letters in order are enough
  (`qawin` finds `quick_access/window.rs`). It lists what git would, so files
  your `.gitignore` skips stay out, and leaves out build and dependency folders
  such as `node_modules`, `target` and `dist`; an empty search shows the files
  at the top of the current project. Enter opens the file where Settings > File
  opening says (the Files view unless you picked otherwise), switching to its
  project first; Copy Path (Cmd+Shift+C) copies its full path. It searches a
  remote computer's projects on that computer, and Ghostex web searches too,
  though opening a file there needs the app. Hotkey: `openQuickAccessFiles`. Filters (Saved/Recovered/Sent, All/Closed/External, project, tags) are
  dropdowns at the right of the search line. Enter runs the selected row;
  Cmd+K, the Actions button at the bottom right, or a right-click lists
  everything else the row can do (star, tag, copy, edit, delete, remove, New
  Prompt) with each action's hotkey. Cmd+Shift+P opens Commands directly to
  search app commands, pane actions, and project actions. Commands on the
  rail (its ⋯ menu) opens the
  same thing, and Settings is the sidebar menu's last row
  (Cmd+, opens it too).
  The Search button on the rail opens Quick Access > Sessions,
  which lists past conversations from every agent CLI with resume and fork,
  with the ones from outside Ghostex on its External tab. History in a project's menu (its ⋯ button or a
  right-click on the project) opens Quick Access > Sessions with that project
  selected and Closed active, ready to search sessions you closed. Enter or a
  click on a closed session brings it back and keeps Quick Access open, so you
  can bring back several in a row; each one leaves the list. With Computers
  (Settings > Sidebar) set to One list, History of a project that is on several computers lists the
  closed sessions of every copy, newest first, each marked with its computer's
  icon and name, and brings one back on its own computer; a computer that isn't
  connected shows a "<computer> is offline" line instead.
  From a terminal, `ghostex previous-sessions [--query text] --json` lists closed
  sessions and `ghostex restore-previous-session --project-id <id> --session-id <id>`
  brings one back.
  Quick Access also discovers existing Claude, Codex, OpenCode, and ZCode
  conversations from outside Ghostex. OpenCode 2 conversations are read from
  OpenCode's background service (or a private one that exits right after, when
  the service is not running); empty, archived, and subagent ones are skipped,
  and opening one resumes it with `opencode --session <session-id>`.
  Opening an imported ZCode conversation resumes it in
  a terminal with `zcode --resume <session-id>`; install the ZCode CLI on that
  computer first. Deleted, archived, running, and subagent ZCode conversations
  are excluded from discovery. With Bots on, Hermes conversations started
  outside Ghostex (in a terminal, the Hermes app, Discord, or Telegram) are
  discovered from every Hermes profile and listed under their bot; opening one
  runs `hermes -p <profile> --resume <session-id>` (`-p default` for the default
  profile). A Discord or Telegram chat continues in that terminal,
  and replies there do not reach the chat app. Other chat apps, cron, empty
  sessions, Discord threads only bots wrote in, and scripted one-shot runs
  (`hermes chat -q`) are left out.
- Import Chats brings chats from Claude Code (the CLI and the Claude desktop
  app's Code tab), T3 Code, and Codex (the CLI and the ChatGPT and Codex
  desktop apps) into the sidebar, from every Claude and Codex account signed in
  on this computer (the default login, `~/.claude-profiles`, `~/.codex-profiles`
  and each account saved in Settings > Accounts), each inside its project
  folder as a sleeping chat with its original title and date. In the desktop app it is
  Import Chats... in the sidebar's menu (☰, the three-lines button):
  one window lists each app with its new chats and the ones already in Ghostex,
  a date range (Last 7 days, Last 30 days, All time), Skip duplicates, Active
  folders and the projects to bring in, then imports with live progress.
  Setup's Bring your chats to Ghostex step offers the same with a switch per
  app and the date range, and while you have fewer
  than three chats a "Bring your chats over" card under Add Project offers it
  until you import or dismiss it. Imported chats sit in their project like any
  other chat, with no tag. On the phone, Import from computer under More in the ☰ menu
  (while a computer is picked) runs the same import on that
  computer with these defaults (last 30 days, folders that still exist, new
  chats only): it lists each app's new chats, imports them with live progress,
  and asks to update Ghostex on a computer whose Ghostex has no Import Chats
  yet; imported chats show in the phone's list like any other. Opening one resumes it
  with the agent it was made with (`claude --resume <id>`, or `codex resume
  <id>` for a Codex chat), in Native chat when that is on. A chat whose
  agent transcript is gone (a T3 Code thread whose Claude or Codex history was
  cleaned up) shows its messages and pictures in its chat like any other and
  continues when you send it a message: Ghostex writes the old chat as a
  handover and hands it, with your message, to a new conversation of the same
  agent in the same chat (same title, same place). The chat reads as one: the
  old messages, a line "Imported from <app>. Continuing it here in Ghostex.",
  then the new ones. Its terminal opens after that first message. Chats whose
  project folder no longer exists are left out unless you include them, and
  then come in as read-only history (sending to one says its folder no longer
  exists). Only local Claude desktop app sessions are listed: cloud
  sessions live only on Anthropic's servers, and Cowork sessions are not
  imported. Subagent side-threads and T3 Code chats with other agents (such as
  Cursor) are skipped. A chat is never imported twice: running the import again
  lists only chats that are new since, and a chat already in Ghostex (one you
  started here, or found through Quick Access) is counted as already there.
  It reads `~/.claude/projects` (or `CLAUDE_CONFIG_DIR`), the Claude desktop
  app's `claude-code-sessions` folder (`~/Library/Application Support/Claude`
  on macOS, `%APPDATA%\Claude` or the Microsoft Store app's
  `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude` on
  Windows, `~/.config/Claude` on Linux) and T3 Code's `~/.t3/userdata` (or
  `T3CODE_HOME`), and changes none of them. It needs Read chats from outside
  Ghostex on (Settings > Accounts). From a terminal, `ghostex import-chats
  [scan]` lists what it would import, `ghostex import-chats run` imports it and
  `ghostex import-chats progress` shows the last import; `--range 7d|30d|all`
  (default 30d), `--source claudeCode|claudeDesktop|t3Code|codex`, `--project
  <folder>`, `--include-missing-folders` and `--no-skip-duplicates` (refresh
  titles and read-only copies) narrow or widen it, and `--json` prints JSON.
- The Sessions search also finds a chat by what was said in it: type words from
  a chat (yours or the agent's) in Quick Access > Sessions, and every open or
  closed chat whose title or messages contain all the words is listed in one
  list, best match first (title matches, then whole words, then word starts,
  newest first among equals). A row matched by its messages shows the matched
  words on a second line under its title, after "You:" or the agent's name. The
  Search Chats hotkey (`openFindPrompts`, default `cmd+shift+f`, Ctrl+Shift+F on
  Windows and Linux) opens Quick Access on Sessions with the cursor in the
  search box. gxserver keeps a word index of every chat's messages in
  `chat-search.sqlite3` in its data folder, built in the background at low
  priority after it starts (a chat shows up once it has been read) and a few
  seconds behind a running chat; it reads the agents' own transcripts and never
  changes them. On the phone, the Sessions search matches chat words the same
  way through the computer and shows the same matched-words line. From a
  terminal, `ghostex sessions search <text> [--project-id <id>] [--limit <n>]
  [--json]` searches the same index and prints each match's session, whose
  words they are and a snippet; `ghostex previous-sessions --query <text>
  --chat-search --json` adds each closed session's `chatMatch` and the open
  sessions' `chatMatches`.
- The Search by Prompt window was retired on 2026-11-27 (its rail item, menu
  row and Quick Access button went with it); its hotkey opens the Sessions
  search instead. `gx f` in a terminal still fuzzy-searches every prompt you
  sent to an agent; Enter resumes that session, and starred prompts stay on
  top. On the phone, Search Prompts in the menu at the top right searches the
  selected computer the same way: the agent, project and Days buttons under the
  search field filter and group the results, the star on a result stars it,
  pull down rebuilds the index, and tapping a result shows the whole prompt
  with Resume, Fork, Copy and Star. It lists prompts from Claude, Codex, Pi,
  OpenCode, Cursor, Grok, Empryo (from every repository Empryo has run in),
  Antigravity, Hermes Agent (every profile), Copilot CLI, Factory Droid, OMP,
  ZCode and Muse Code (the Muse Code chats you ran in Ghostex, read from the
  copy Ghostex keeps of each), and a prompt can be forked into Claude, Codex,
  Pi, OpenCode, Cursor or Grok.
- Delayed Send (off until you turn it on in Settings > Extensions) opens Session Automations. Send Enter defaults to **When all
  agents finish**. It can also run after a delay, when this agent finishes, or
  **When a specific agent finishes**. Choose the specific agent from the Agent sessions
  on the same computer; sleeping sessions are excluded. Ghostex waits until the
  selected agent has remained idle for 10 seconds and restarts that wait if it
  resumes work. Close After Done (also off until you turn it on in Settings >
  Extensions) closes a session once its agent finishes.
- One chat, whichever agent, project or computer it is on. The chat keeps its row,
  title, pin, tag, links and unsent text, and queued messages go to the agent that
  takes over. A line in the chat shows each change, like "Switched from Claude to
  Codex" or "Moved from laptop to studio", and everything above it stays readable.
  - **Another agent**: pick one of its models in the model list. When the agent is
    idle that is one click; while it is working Ghostex asks first (**Stop and
    switch**). The new agent gets the conversation with your next message: the last
    20 turns, and a file with the rest that it can open. Switching back continues
    the first agent's own conversation, with only what it missed. If the new agent
    can't start or isn't signed in, the chat stays with the one it had and a card
    says why.
  - **Another project or computer**: click the pill above the chat box that names
    the project and branch, then the project or the computer at the top of its card,
    and pick where the chat goes. Its pictures and files outside the project go
    along to another computer. The code doesn't: changes you haven't pushed stay
    where they are, and Ghostex asks first when the branch over there is a different
    one. The chat leaves the first computer's list; with the same project shown once
    for all your computers, its row stays in place. Links to it open it where it is
    now. Both computers need this version of Ghostex.
  - Coordinators, their threads, GBots, Ghostex AI and Cloud Box chats change agent
    the same way: a coordinator keeps its goal, instructions, memory, threads and
    board items, a thread its task, and a GBot its own instructions and approval
    level. They stay in their project and on their computer. A box you run on your
    own machine and Claude's cloud sessions keep their agent, because their
    conversation is inside the box. A message from before a change can't be edited
    or rewound, but you can fork from it.
  - From the command line: `ghostex switch-chat-agent <chat> --agent-id <agent>` and
    `ghostex move-session-to-project <chat> --to <project>`.
- Export (a session's right-click menu > More) saves the conversation to a Markdown
  file and shows its path to copy. Include, closed at first and with everything off,
  chooses what else the file holds: Commands & output, File changes and Reasoning.
  Files the conversation points at outside the project (pasted images and
  attachments) are copied next to it; anything that looks like a key or password
  never is.
  Include also holds History. At first the file keeps the last 20 turns, a turn
  being your message and everything up to your next one, and the slider picks 1,
  2, 3, 5, 10, 20, 50 or 100 of them. The top of the file then lists what you
  asked in the older turns, one line each. Turn on **Whole conversation** to keep
  all of it. Under the slider the dialog says what that comes to, like "10 of 120
  turns · about 9k tokens (the whole is 87k)", and the Include heading sums it up,
  like "Last 10 turns · Messages only". Export remembers all of this for next time.
  On a computer running a Ghostex from before History, it is hidden and the file has
  the whole conversation.
- Drag a session onto another project in the Project sidebar to move the chat there.
  The project's header lights up while you drag (or the session group's, and the chat
  joins that group). If the agent is still working, Ghostex asks before it stops it. A
  draft, a terminal, a browser tab, a coordinator and its threads can't be dragged
  there, so they light nothing. Only the row you drag moves, also when several are
  selected.

Related settings: `autoSleep*`, `keepViewsLoaded`, `clickToWakeSleepingSessions`,
`dimSleepingSessions`, `dimInactiveProjects`, `wakeSleepingSessionsOnSelect`,
`showSessionIdInTerminalPanes`, `sessionTitleGenerationAgent`,
`renameSessionOnDoubleClick`.

## Session Chat

Session Chat renders the same agent session as a chat GUI: composer with
image paste and Ctrl+G rich prompt editor, a prompt queue that sends when the
agent stops (a queued message with pictures shows their count; click or tap a
queued message to see all of it and its pictures; Pause on a queued message
keeps it at the bottom of the queue, dimmed with a Paused chip, and it never
sends on its own until you press Resume, while Send now still sends it at once), transcript with thinking, tool, and edit cards, subagent
transcripts, question and approval cards, rewind, and a note per session (with
the Session notes extension on).
**Chat settings** are on three Settings pages: Chat (the default view, tips on new
chats, question cards, Live pages, the Inbox, Read aloud and Marked handovers),
**Chat Box** (`ghostex settings open --tab chatBox`: its buttons, how it sends, queues
and interrupts, and the cards above it) and **Chat Transcript** (`--tab chatTranscript`:
its width, your messages and the agent's replies, spacing, file edit previews and Quiet
View). Chat Box and Chat Transcript each show a small preview beside their settings
that changes as you change them; point at a setting to outline what it changes.
**Approvals above the chat box**: when the agent asks for permission (a Claude
Code or Codex permission prompt, a folder-trust question, a hook's Allow / Deny),
it shows as a row in the list above the chat box with the whole command (its
first lines, then Show N more lines), the agent's warning when it gave one, and
the agent's own answers (Yes, No, "Yes, and don't ask again for …"). Click the
row for everything the agent showed. ⌘↩ (Ctrl+Enter on Windows and Linux)
answers Yes only while the chat box is empty; with a draft it sends the draft.
Once Ghostex has the answer, the row says Approved or Denied (or the words you
picked, such as "Yes, and don't ask again for …") and the command for a few seconds, then leaves; the list above the chat box is
the only bar there, with the agent's status on its top line. While the chat box
is maximized, or a question card is open, the approval shows as its own card.
An OMP bash approval keeps Allow and Deny, in the chat, on the phone and in a
coordinator, when OMP's dialog shows its command on one line, as the last line
of the request details above the choices (Approve, Deny and the key hints below
them don't count), and that command is exactly the card's. Spaces at the end of
a command are not compared, because the terminal cannot show them, so an older
card can answer a newer command that differs from its own only in spaces at its
end.
An OMP approval that Ghostex cannot firmly tie to its request (one that shows
only "Allow tool: <name>", such as a commit approval, and a bash command over
several lines, one OMP or the card cut short, one that ends in a backslash, a
tab or another kind of space, or one with a line below the command in the
request details, above the choices: the folder or safety-check lines OMP
sometimes adds there look the same as a command's next line) shows "OMP is
waiting for tool approval": answer it in the terminal. In the desktop chat that
card has only its Terminal view button, no
keys and no live view of the terminal; in a wide chat the terminal's last lines
are behind Show terminal output. In a coordinator the card has no Terminal view
button and no Allow or Deny; its "Only you can answer this" line opens the
thread, whose own card has Terminal view. On the phone the card depends on the
app version: versions from before this change still show the terminal's lines
with arrow, Enter and Esc buttons there, and those type
nothing. Keys typed on that card are not passed to OMP, also after you started
a message in OMP's dialog ("Deny and send message"); Ghostex says to answer it
in the terminal. A key from another OMP card is checked against the screen
right before it is typed, and is not typed if an approval is up then; Allow,
Deny and OMP's rows are typed only if that same check still shows the card's
request. Between that check and the keys reaching the terminal there is a gap
Ghostex cannot close, and its length is not measured: if the terminal changes
then (someone types in it, the call is aborted or OMP gives up waiting), the
keys reach whatever it shows.
So answer an approval either in the chat or in the terminal, not in both at once.
Right after an earlier OMP approval with answer rows, the next approval can
show those rows for a moment until Ghostex reads the screen again; tapping one
is refused. If two devices answer the same OMP approval card in a coordinator at
the same moment, the coordinator can show the other device's choice as the
answer; the keys typed are only those the check above allows for the dialog on
screen.
Voice mode still answers OMP's own rows, but only the ones it read out to you:
if OMP shows something else by the time you answer, nothing is answered and it
has to read the new choices out first. For an OMP approval that is answered in
the terminal, voice mode tells you to answer it there and answers nothing. A row
picked with `ghostex answer-session-chat-prompt`, or from an app version from
before 2026-11-05, is answered in the terminal.
**Quote or reply to part of the chat**: select any text in the chat (a reply,
your own message, tool output or code) and a small bar of buttons shows by
where you let go: Copy, Add to Chat (puts the text in the chat box as a quote
pill) and Reply (opens a small box for your answer, which goes in after the
pill). The bar goes away when you click elsewhere, scroll or press Escape. The
same three are in the right-click menu. With Type to reply on (`chatTypeToReply`,
on by default, Settings > Chat Transcript > Power User Flags), you can skip the Reply button: select the text
and start typing, and the Reply box opens with what you type in it.
**Quote pills**: a quote sits in the chat box as one small pill showing its
first words; point at it to read the whole quote. Drag a pill to move it
anywhere in the chat box. Double-click it (or right-click it and pick Expand
text) to turn it into the plain quote, each line starting with "> ", with an
empty line above and below. Right-click it and pick Go to message to jump to
the message it came from, which flashes. The agent always gets the plain
"> " quote. Your sent message shows the quote as the same pill again, with
the same hover, Go to message and Expand text (on the phone, hold the pill
for both). A ⋯ menu's Reply on an agent's reply quotes the whole reply the
same way. With Copy on select on (`chatCopyOnSelect`,
off by default, Settings > Chat Transcript > Power User Flags), the selected text is also copied
to the clipboard right away, as in the terminal; the chat box is not affected.
**Send terminal output to the chat** (on the computer): select text in a
terminal, right-click and choose Add to Chat. It joins the chat box as a pill
such as "Terminal, 18 lines"; point at the pill to see the text. The agent gets
the text as a code block under "Terminal output:". It goes to the chat of the
terminal's own agent session (which switches to its chat), else to the chat
you used last on screen; the row shows only while a chat can take it. A chat
of a session on another computer gets the code block as text instead of a pill.
A terminal's right-click menu also has Copy, Paste and Select All, which selects
the whole scrollback and screen.
On the computer, pointing at a command in a
reply shows Copy and Paste in terminal at the command's bottom right.
**Tips on new chats**: a new chat shows a card of tips under "What should we
build with …?", one tip at a time: first how to report a bug (Send Bug /
Feedback with Collect details with AI to help the developer), split the view by dragging a
session from the sidebar, start a coordinator and use Ghostex from your phone,
then the rest of the app in a new order each day. Previous and Next walk the
tips, and each new chat opens on the next one. Got it hides that tip for good,
on every chat; once every tip is read the card stops showing. Hide tips (the
card's ⋯ button) or Settings > Chat > Tips on new chats turns the card off,
and Show tips again (in the same page's Power User Flags) brings back every tip you
marked Got it.
The card steps aside in a short window, so the chat box never moves. The Tips &
Tricks panel is gone; tips you had marked read there stay read. Setting:
`newChatTips`.
On the phone, OMP's **Advisor shared notes** card starts as one row with counts
by severity. Tap it to read the notes with their severity labels, then tap again
to fold it. An OMP background job stopped before it finishes has a muted cross
and name rather than the red failure mark.
A pasted or attached image shows in the chat box as one chip, such as Image #1,
on the computer and the phone alike: the cursor and arrow keys step over it, and
Backspace right after it removes it. What is sent is the image reference itself.
On the computer, Ghostex saves pasted images at up to 32 MiB; it converts BMP
and TIFF to PNG and reduces very large pictures when needed. OpenCode reduces large
images further when sending them to its service. If an image still cannot fit,
the chat box shows its size and the limit.
A picture pasted straight into Claude Code outside Ghostex (as in a chat brought
in with Import Chats...) shows in its message the same way as one pasted in
Ghostex: Ghostex keeps one copy of it on this computer and shows its thumbnail.
Press Enter while a pasted, dropped or attached picture is still being saved and
the message is sent at once: it moves into the chat with a loading tile where the
picture will be, and goes to the agent the moment the picture is in. When saving
takes more than a moment, the message gets a spinner and the Back to composer
arrow beside it; the arrow puts the text back in the
chat box until the message leaves, and the picture lands there instead. If the
picture can't be saved, the message comes back to the chat box and its error card
says why. The phone's Send works while a picture uploads, the same way.
On the computer and in the browser, pasting more than 32 KB of text into the chat
box (about 600 lines of code) saves it as a text file instead: it shows as a file
tile and the agent reads the file. A short notice says so; its Keep inline button
puts the pasted text back in the chat box as plain text. The phone pastes long
text as text.
A message you send is the chat's last message the moment you press Enter, with
a spinner beside it while it is on its way (or the play button of a message
waiting behind a working agent), and it reaches the agent once. If Ghostex's
service is restarting or not answering, the message stays where it is, says
"Couldn't reach Ghostex. It may be restarting. It sends by itself when it
answers." under it, and goes by itself; you do not send it again. A message held
because a dialog on the agent's terminal has its input says so the same way and
goes when the dialog is gone. Only a message that cannot be sent at all (the
session is gone, the text was refused) stops: it stays in the chat with the
reason under it and Retry, Edit and Remove. Edit is the only thing that moves
its words back to the chat box (Escape still takes back a message that has not
left). An answer given in a coordinator's list or Work panel waits out a
restarting service the same way.
If two copies of Ghostex on one computer use the same port, only one can run. The
other says "Another copy of Ghostex is using port ...", with the app it is, its
version when that copy says it, and its process number. End that process (and
remove or update the old copy), then try again; Ghostex never stops it for you.
Connecting to a computer that has this problem says the same.
A chat you open while Ghostex is busy shows the copy it saved last time at once,
with "Updating" above the chat box until Ghostex answers. After 10 seconds the
line says "Ghostex is busy, so this may be out of date." with Try now; the chat
updates by itself as soon as Ghostex answers. Very long chats keep their newest
messages in that copy.
Type `/` in the chat box to pick one of the agent's skills (`$` opens the same
list), `@` to mention a project file or a model of one of your agents, `#` for a message of
this chat or one of the project's pull requests, and `+` (at the start or after a space) to mention another agent
session. On the phone, the list opens on this chat's project. Tap the project name
beside **Agents** to switch projects or choose **All projects** to see agents grouped
by project. On desktop, one list shows every reachable agent, newest first, with
the project name for agents in other projects. When several computers are in the
list, the icon at the end of each row identifies the computer. Hover or long-press
it for the name. Type to search by title, project or computer. The current chat
is marked **This chat**. A picked session
goes in as a mention, `[<title>](<Global Ref>)`, which the agent can pass to
`ghostex agents send`. The skills list holds the skills that agent's own CLI loads: its
home skills folders (Codex, Pi, Cursor and GitHub Copilot also read
`~/.agents/skills`, and Cursor lists its own built-in skills too) and the skills folders inside the session's project. For Claude Code it also holds the skills and commands of its enabled plugins, named `plugin:name`, under Custom commands. A picked skill shows as a `/skill-name` pill with every agent, and each agent receives it the way it runs skills itself:
`/skill-name` for Claude Code, Copilot and Cursor, `$skill-name` for
Codex, `/skill:skill-name` for Pi and `@skill-name` for OpenCode. A skill name
you type yourself (`/skill-name` or `$skill-name`, without picking it) becomes
the same pill when you send, as long as the list has that skill.
Skills, under More in the chat's More actions menu and in the ⋯ menu
under a terminal view (on the computer and the phone), lists the Ghostex skills
the session's agent has installed: in the chat a skill goes into the chat box as
that pill, and in the terminal it is typed into the agent's input; neither sends
it. Its last row, Manage skills, opens the Agents Hub (on the phone, Settings >
Agents Hub for that computer and project).
Choose ••• > **Attach a file or folder** in the chat box to attach images, files, or folders. On Linux, choose
**Images or files…** or **Folders…** before selecting items in the system picker;
the terminal's attachment action offers the same choices.
Click a picture in the chat (a thumbnail, or a picture in a reply) to open it
full size. The viewer goes through every picture in the chat, in order: on the
computer press the Left and Right arrow keys, or move the pointer near the left
or right edge for a round previous or next button; on the phone swipe sideways
(when not zoomed in) or tap the buttons at the sides. A counter such as 3 / 6
shows where you are, each picture opens fitted to the window, and Escape (or a
click beside the picture) closes it.
To draw on a picture before you send it, hover its thumbnail in the chat box and
click the pencil in its top-left corner, or click **Mark up** (the pencil) in
the picture viewer's toolbar or its right-click menu. The picture opens in the
Ghostex Capture editor (crop, arrows, text, rectangles). **Save** puts the
marked-up picture in place of the one in the chat box; a picture from the chat
itself (a sent message or an agent's reply) comes back as a new attachment with
**Add to chat box**. **Discard** or Escape leaves everything as it was. Mark up
is on the computer app only, not in a browser or on the phone.
When the agent opens a picture file (Claude's Read, Codex's view image,
OpenCode's read, or any agent reading an image), its row in the chat shows a
small thumbnail of it at the row's right, beside its duration. When the turn folds into "Worked for …" or "Previous
turn", the pictures it read stay in view inside that card, under its title,
and the card counts them ("3 images") beside its tool calls. Other closed folds
(summary mode's "Active work", a step's folded tool calls) keep theirs under
the fold. The thumbnails sit on one row; when there are more than fit, scroll
it sideways with the mouse wheel or a sideways trackpad swipe (swipe on the
phone). Clicking one opens the picture viewer, and the arrows step through them
with the chat's other pictures. The picture is read from the computer the
session runs on, so it works for remote sessions and on the phone; a file that
has since been deleted shows a small missing-picture square. A picture you
already pasted or attached in your own message stays out of a closed fold's
thumbnails and its "N images" count; open the fold and the row that read it
still shows it, so you can see which picture "Read" means.
Dictate is the microphone button in the chat box (always shown, right next to
Send) and on the terminal bar, on a Mac, Windows and Linux: press it, talk, and press it
again to stop. In the chat session you are in, the Dictate hotkey, Option+Ctrl+Space
(Ctrl+Alt+Space on Windows and Linux), does the same as the chat box's microphone in
Auto mode: tap it to start and tap again to stop, or hold it for 300 ms or more
and it stops when you let go (Settings > Dictation > Hotkey mode also offers Toggle
and Hold). When macOS already uses Option+Ctrl+Space to switch input sources,
Settings > Hotkeys says so under Dictate and offers Option+Ctrl+D with one
click; like every hotkey it can be changed there. What you said goes into the chat box (or is typed into that
session's terminal) and is never sent by itself. On the computer and the phone, in
versions newer than 11.3.0, a dictation you start while the caret is in a text box
of a question form in the chat (a question's note, the note under "Other / none of
these", a text answer, or "Anything else?") is typed into that box instead, at its
caret. The box shows a small microphone while it waits for your words, touching
another box while you talk does not move them, and if the form is sent or answered
before they arrive they go into the chat box. Transcribe again and Transcribe
previous always type into the chat box, and so does every dictation in 11.3.0
and earlier. Dictate records first and
transcribes second: your voice is saved as a recording while you talk, and only
after you stop is it turned into text by the engine you picked in Settings >
Dictation: Hex, the recommended engine, Superwhisper on Linux, or OpenAI's or
xAI's speech-to-text
(both need that provider's API key, which stays on this computer). Hex 3 is the
free local dictation app from anomalyco/hex (macOS on Apple silicon, Windows and
Linux): it transcribes with its own models while it runs on that computer, with
no key and no internet, and the recording never leaves it. Ghostex no longer has
a speech model of its own; Hex replaced it. To set Hex up, pick Hex as the
engine and follow its row: Install Hex asks you to confirm, then your
computer's own prompt (Touch ID, Windows Hello or your password), and Ghostex
downloads Hex 3 from anoma.ly, checks that it is the official version and installs
it for you. A Mac needs no Homebrew for it. A link beside it opens Hex's website
(anoma.ly/hex) to download it yourself. If the install fails, the row says why and
Install Hex tries again. An older Hex without Hex 3's local API counts
as not installed. Then open Hex (Open Hex starts it and checks again by itself),
allow the microphone and download a model in Hex's
settings (Parakeet v3 for English and 24 European languages, Whisper for the
rest); Ghostex finds it by itself and the row becomes a picker of the models
Hex has ready. You don't need to keep Hex open: when you dictate and Hex isn't
running, Ghostex opens it in the background, with no window, and waits for it, so the
recording is transcribed anyway (from the phone too). If Hex isn't installed or
has no model yet, the recording is kept and transcribed by itself once Hex is
ready, for up to an hour; while the card above the microphone still shows, the
words are typed into the chat box then. After that, Try again does it. When Hex
isn't running, the row says "Hex isn't running" with Open Hex and Check again
buttons.
On a Linux computer with Superwhisper installed (Omarchy comes with it), the
engine picker also offers Superwhisper: Ghostex hands each recording to
Superwhisper on that computer and puts the text it returns into the chat box,
including dictations from the phone, without Superwhisper pasting anything
itself. Superwhisper uses its own processing mode, language, tone and
vocabulary, so Dictation's Language row is hidden while it is the engine; change
them in Superwhisper's settings (or ask an agent to, with the `superwhisper`
command). Ghostex starts Superwhisper's service when needed.
A computer that used Ghostex's old built-in model moves to Hex (never to a paid
engine), and Ghostex deletes the speech models that model downloaded by itself.
Moving to Hex never installs or opens Hex: it stays off the computer until you
install it here or from Settings > Updates.
A new install
picks the xAI or OpenAI key when one is saved, Superwhisper when there is no key
and it is installed (Linux), and Hex otherwise, then keeps that choice until you
change it; Dictate never switches engine by itself. Each
computer has its own engine, and the phone changes it for each computer in its
Settings > Voice. The phone records and the computer transcribes, so with Hex
picked there, the phone's dictation uses Hex on that computer. To let the phone do
it by itself, turn on Dictate on this phone in the phone's Settings > Voice: the
phone's own speech recognizer is quicker and usually less accurate, and keeps no
recording. The text goes into the chat box as the engine wrote it:
Ghostex no longer polishes it with AI, removes filler words or keeps a
dictionary of its own. For punctuation fixes, filler removal or words it should
spell your way, use Hex's own settings (with OpenAI or xAI, names are misheard
more often). Hover the microphone to see what will transcribe:
"Dictate · Hex, Parakeet v3" (or "OpenAI gpt-4o-transcribe", "xAI speech to
text") over the hotkey, or what is missing, such as Hex not running or no key.

Settings > Dictation, under Input in the Settings sidebar with Voice Agent right
below it, holds Dictate. Speech to text comes first: Engine (Hex, where Hex 3
runs on that computer, OpenAI or xAI), right under it the key the picked cloud
engine needs (OpenAI API key or xAI API key; the Voice Agent uses the same key,
and the row says so), the Hex row while Hex is the engine, Language (Auto-detect
or one language), Hotkey (with Change… to Settings > Hotkeys), Hotkey mode (Auto,
Toggle or Hold) and
Microphone (System default or one input device; a device that is unplugged
falls back to the default) and Insert with spacing (adds a space before or after
the text when the characters next to the caret need one, so text dictated
mid-sentence is spaced on both sides but never before a comma), then
Past recordings. With a remote machine saved, a Machine picker at the top
switches Dictate's engine and language to that computer, which transcribes its
sessions; it lists this computer and the remote machines connected right now
("Only connected computers shown" at the bottom of its list), and goes back to this
computer when the picked one disconnects (the key row then saves that computer's
key, which is kept there); the
hotkey mode, the microphone and Insert with spacing belong to the computer you
are at. Settings > Voice Agent keeps the voice agent's own provider (xAI Grok
Voice or OpenAI GPT Realtime), so Dictate can stay on Hex while calls use xAI
or OpenAI; the key that provider needs sits right under it, and it is the same
key Dictation uses. Settings > Voice Agent has the same Machine picker: with a
remote machine picked every voice agent setting on the page is that computer's:
its provider and key (or Use my ChatGPT sign-in when Codex is signed in there),
voice, speed, language, call mode, turn words, read-out and memory, all saved on
that computer. That is how a computer that runs Ghostex's server only gets its
voice key. On the phone,
Settings > Voice shows the same Provider and key rows for the computer picked at
its top. A problem with the provider or the connection never loses
what you said: when the transcription fails, a small card above the microphone
says what went wrong in plain words and that your recording is safe in Settings >
Dictation > Past recordings (no key, a refused key, Hex not installed, no
internet, too many requests, credit or plan usage, audio the provider couldn't
read), with Add key or Check key, which opens that key's field in Settings >
Dictation, Install Hex when Hex isn't installed, Open settings, which opens
Settings > Dictation at the engine, and Try again; hover its sentence for the provider's own words when it gave any. A
microphone Ghostex can't use and a recording with no words show the same kind of
card; hover a card for its ✕ on the corner. Every recording and its text stay in
Past recordings for 60 days, or until you delete them, with Play, Copy and Transcribe.
While the engine can't transcribe at all (Hex not installed, no key), the
microphone is greyed: pressing it records nothing and the card says why, with
Install Hex or Open settings to fix it or pick another engine. In
the chat box, a small pill right above the microphone shows what Dictate is
doing: ✕ to cancel, the recording time and a live waveform of your voice while
you talk (so you can see the microphone hears you; after 3 seconds of silence it
says "Can't hear you"), then Transcribing. With Hex, in versions newer than 14.0.0, the
words show above the pill while you are still talking, and the finished text is typed in
when you stop; the other engines give their text only after you stop. Esc cancels too. A cancelled recording is never
lost: right after a cancel the pill says "Dictation cancelled" with Restore, which
types that recording where it was going, and later you can rest the pointer on the
microphone (or right-click it) and choose Transcribe previous to type the newest
recording that has no text yet into the chat box. A Live page's text boxes do the
same: after Esc cancels, the box says "Dictation cancelled" with Restore. A recording running when its chat or page closes, or
when Ghostex quits or crashes, is kept too and shows in Past recordings. On the
terminal bar, press the microphone again while it transcribes to cancel, and
right-click it for Transcribe previous. Every recording is listed in Settings >
Dictation > Past recordings. On the phone (Android or iPhone), Dictate is the microphone right next to Send in
the chat box, which stays there even when other buttons move into More actions; it
uses the engine (and key) of the computer the chat lives on, keeps the recording on the phone
until that computer has it, shows the recording time with a live waveform, then
Transcribing, above the chat box (with the words so far while you talk, when that computer
uses Hex or Dictate on this phone is on; in phone apps newer than 14.0.0, an Android phone
on Android 13 or newer shows them itself with every engine, and the computer still
writes the final text), and when something goes wrong a card that says
your recording is safe with Try again (or Open settings); the microphone is
greyed while that computer's engine can't transcribe, and a long press on it
offers Transcribe previous.
Settings: `dictateHotkeyMode`, `dictateMicrophone`, `dictateInsertSpacing` (this computer's own); Dictate's engine and language are saved by each computer's gxserver and changed in Settings > Dictation (`ghostex settings open --tab dictation`). Hotkey: Dictate (`toggleDictation`).
Read aloud speaks the agent's replies, so you can follow a session while you
drive or walk. It is in beta and off by default: switch on Read aloud in
Settings > Extensions > Staff picks (or the Beta tab). On the computer, point at an
agent's final reply, click the ⋯ beside its time and choose Read aloud; on
the reply being read it becomes Stop reading. Turn on Auto-read in the chat's
More actions (⋯) menu, under View, to hear each finished reply of the chat you are looking
at; while something is read, the same menu has Stop Reading. Only the agent's
final reply of each turn is read, never your messages, tool calls or thinking.
Code blocks and tables are skipped with a short note, links are read by their
name and a file path by its file name, and a turn that ends with a question says
"The agent is asking you a question." Switching to another chat or sending a
message stops the reading, and Auto-read stays quiet while you talk with the
voice agent or dictate. Auto-read starts off each time Ghostex opens. Pick the
voice and the speed on Settings > Chat (Read aloud voice, Read aloud speed);
Ghostex in a browser uses the same speed. Two hotkeys, Read Last Reply Aloud and
Stop Reading, have no key until you set one in Settings > Hotkeys. Read aloud
uses the device's own voices: it speaks in the Mac app and in Ghostex in a
browser; the Windows app does not speak yet and the Linux app has no voice, so
use the phone or a browser there. On the phone, Read aloud works in the chats of
a computer that has it switched on: hold a reply and choose Read aloud (Stop
reading on the reply being read), and Auto-read and Stop Reading are in the
chat's ⋯ menu. The phone has its own voice and speed under Read aloud in its
Settings > Chat, shown while one of your computers has it on. Auto-read keeps
reading with the phone locked or Ghostex in the background: a "Voice mode on"
notification shows it, with Pause (Resume) and Stop. On an iPhone there is no
such notification: a reply being read keeps playing with the phone locked, and
Stop Reading is in the chat's ⋯ menu. If the phone cannot reach
the computer for 5 minutes, Auto-read turns itself off and says so; if Ghostex
on that computer is too old to stay connected in the background, the phone asks
you to update it there (`readAloudHidden`, `readAloudVoice`,
`readAloudRate`).
A long code block shows its first lines and scrolls inside the block; the arrows
button in the block's header shows the whole block, and again collapses it.
Run in terminal: when an agent's reply shows a shell command in a code block (a
bash, sh, zsh, shell or console block, or a block that starts with `!`), the
block's header has a Run button beside wrap and Copy. Run types the command into
a terminal of the Commands pane and presses Enter: the pane's current terminal
tab when it is free (not running something and not an Action's tab), otherwise
a new tab. The pane opens on that tab so you can answer login prompts or menus.
A command written as inline code (such as `npm install` or
`cd my-app && npx vercel login`) shows a small bar when you hover it, above the
command or below it when there is no room above: Copy, and Paste in terminal,
which types the command into the same kind of Commands pane terminal without
pressing Enter. Text you had half-typed at that terminal's prompt is cleared
first. Neither ever types into the agent's terminal. A leading `!` (the agent's
way of asking you to run it) is dropped; a console block runs only its `$ `
lines. A session on another computer runs it on that computer. On the phone, a
code block's Run sits beside its copy button, and holding a reply with one
inline command offers Copy command and Paste in terminal; the phone types into
the project's free Commands pane terminal on the computer (or a new terminal
when there is none) and opens it as a tab. From a shell:
`ghostex run-in-terminal --project-id <id> --session-id <id> --command
"<command>"` (add `--paste` to type it without running it).
Run in terminal beside other commands Ghostex shows: where Ghostex asks you to
run a command yourself because it needs your password, a sign-in or your
answers, a **Run in terminal** button sits next to it. It opens a new terminal in
No project (in your home folder) with the command typed in and never presses Enter,
so you check it, press Enter and type your password there. It is there for the
Linux update and Go back commands (Settings > Updates), `gh auth login`,
`glab auth login` and `gh auth refresh -s read:project` (Add Project, a failed
clone in the jobs list, the Workspaces page, the Work page's GitHub Projects
notice, Start Work after creating a ticket), `gws auth setup` (Settings >
Connectors, before Google Workspace has a sign-in client), the `ssh` sign-in a
computer that reuses your SSH connection asks for (Settings > Devices), the
OpenSSH install or start line when Turn on SSH can't ask for your password
(Settings > Devices, Connect a computer), `ghostex team deploy`, `slack-connect`
and `linear-connect` for a team's owners (Settings > Workspaces), the Claude
Swap and Codex Swap installs (Settings > Accounts), `bun upgrade` (Settings >
Agents), the Linux system tools install where there is no password dialog
(Settings > Integrations > Tools, Settings > Accounts) and each Cloud Boxes setup
step. On the phone, a computer's Skills and tools rows that need a terminal get
the same button: the computer opens the terminal and the phone shows it. From a
shell: `ghostex shown-command open <id>` (`ghostex shown-command help` lists
the ids).
A long message you sent (more than 20 lines or 2,000 characters, such as a
pasted log) shows its first lines with Show more under them; Show less folds it
again. Copy still copies the whole message.
Under your own messages and an agent's final reply, a quiet line shows the time
(hover it for the full date; under your own messages it sits at the bubble's edge).
Point at the message, its time or that line and a ⋯ button appears beside the
time. Click ⋯ for the message's actions:
Copy message, Reply (quotes the whole reply as a quote pill), Reply by
Annotating, Save to Markdown and Read aloud for an agent's final reply; Copy message, Save prompt and Rewind to here for your own
messages, plus Edit message, Back to composer and Delete message while one still
waits for the agent.
Message IDs: every message you write in a chat gets an ID that counts up in that
chat (M1, M2, M3…), so you can point back to it instead of pasting it again. The ID
is not shown under the message: the ⋯ menu's Copy reference copies it as a link
that pastes into any chat box as its pill
(`[Fix the sidebar spacing](message:G9jt7.M12)`: the message's first line that is
not empty or very short, cut to 25 characters, with the session's ID kept in the
link so it works from any chat), and Reference in chat puts the same pill in the
chat box. Typing #M in the chat box lists your messages in this chat, newest
first (#M1 narrows them to M1, M10, M12…); pick one for its pill. Hover the pill
to see its ID, and click it in a sent message to scroll there. When you send a message that
points at one (a pill, #M12, or G9jt7.M12 for another chat's; a bare M12 stays
plain text), the agent gets the ID and, at the bottom of your message, the start
of the one you pointed at: up to 6 lines and 600 characters, whole lines first (a
longer line is cut at a word). Up to 5 are quoted per message; any more are named
there without their words. The chat shows only your words. Only messages you send
yourself carry quotes: a Collab guest's or another agent's never do. Agents read the whole message with
`ghostex message show M12` and list them with `ghostex message list`. Numbers are
never reused (after Rewind to here the next message gets a new one), a fork keeps
the numbers up to where it was cut, a queued message gets its number once the
agent has it, and only messages written after the update that added IDs have one.
History: once a chat has a message you sent, the strip at the top of the chat box
shows a History pill (a clock with a backward arrow; on the phone, after the view
chips). Click it for
every message you sent in this chat as a card: its words (up to 3 lines), its
pictures and files, and its time (hover the time for the full date). The oldest is
at the top and the list opens scrolled to your latest 20; scroll up and older
messages load before you reach the top, 40 at a time, including messages sent
before message IDs existed. Opened again, it shows at once (the last few chats'
lists are kept) and adds what you sent since. Search
your words or file names, or type M3 for that message; All, With attachments and
Text only narrow the list. Click a card to put its message (words and pictures)
in the chat box: History closes, the message goes below anything already there
after a blank line, and the caret sits at its end. Point at a card for Copy, Jump
to message (the arrow, which scrolls the chat to it) and ⋯ at its top right; ⋯
lists the rest by name, in the order of the ⋯ under a message: Copy reference
and Reference in chat (a message with an ID), Jump to message and Put back in the
chat box, then Rewind to here and Fork from here where the message's own ⋯ menu
offers them. On the phone, tap a card to put it in the chat box and hold it for
Copy, Jump to message and the rest as named buttons. Answers you sent from a Live
page or a question form show as one line, Answered “Receipt layout” page (or
Answered “<form>”), and clicking or tapping that card opens the page again (a
form shows in its popup); search finds them by the page's or form's title.
Questions, work items and Live pages have the same two rows, **Copy reference**
and **Reference in chat**: in the ⋯ and right-click menus of the rows above the
chat box and of Needs you, on a card in the Work panel, on a question in a form
(its ⋯ on the computer, a tap on its tag on the phone) and in a Live
page's ⋯ menu (on a page card on the phone). The pill shows the title, cut to 25
characters, with the kind's icon (a question's pink, a page's blue, a work
item's as before); hover it for its tag. Copy reference of a question keeps the
chat's ID in the link (`question:G9jt7.Q12`), so it works from any chat. Point at
one in the chat box (one of those rows, or a pasted link) and the agent gets a short quote of
it at the bottom of your message: a question's words, choices, whether it is
answered and the answer; a work item's state, latest line and the thread on it; a
Live page's file and its open questions. Up to 5 are quoted per message, as with
messages. Agents read a whole question with `ghostex question show Q12`.
Select words in the chat and right-click them for Copy, Add to Chat (puts
them in the chat box as a quote pill) and Reply, which opens a small box for your answer:
By default, **Add to prompt** (Option+Enter on Mac, Alt+Enter on Windows and Linux)
appends the quote and your reply to the chat box. **Send reply** (Enter, also
Cmd+Enter on Mac or Ctrl+Enter elsewhere) sends the combined draft.
In Settings > Hotkeys, search for “inline Reply” to change either shortcut.
For example, set Send reply to Cmd+Enter (Ctrl+Enter on Windows and Linux),
then Add to prompt to Enter. These shortcuts apply only while typing a quoted reply.
If both have the same key, it adds to the prompt until you choose separate keys.
Shift+Enter starts a new line and Escape closes the box.
On the phone there is no hover. Hold a message's words to select them (drag
the handles to change the selection); the menu that appears offers Copy, Add to
Chat, which quotes the selected words into the chat box, and More, which opens
the message's menu with Copy and Add to Chat for the whole message, Reply for
the words you selected, and the same actions. A selection stays inside one paragraph, list item, table cell or code
block, so use More > Copy for a whole message. Holding a message beside its
words opens that menu straight away, and holding a link opens the link's own
menu. Nothing shows under a message until you do.
Hover the time to see the full date. When the session you are in shows its
chat, Cmd+Shift+; copies the last code block the agent wrote and Cmd+Shift+C
copies the agent's last reply (Mac only; on Windows and Linux Ctrl+Shift+C stays
terminal copy). Focus Chat Box, which moves the keyboard to the chat box from
anywhere in the window, has no default key; set one in Settings > Hotkeys.
The chat box edits like VS Code: Up on the first line jumps to the start and
Down on the last line to the end, Option+Up/Down moves the current line,
Option+Shift+Up/Down duplicates it, Cmd+Shift+K deletes it, Cmd+L selects it,
and with nothing selected Cmd+X cuts the whole line and Cmd+C copies it (Alt and
Ctrl on Windows and Linux).
Type `/` at the start of the chat box to browse the agent's skills, its custom
and plugin commands, and its built-in commands, each under its own heading;
later in a message, `/` lists only the skills (a `/` word that names no skill,
such as a path, stays plain text).
In Claude Code, Codex, and OpenCode chats, start a message with `!` to run a shell command
in that agent's session, for example `! pwd`. The command and its output appear
in the chat.
When a chat extension is on, the strip at the top of the chat box shows its **Extensions** pill (the
extension's own name when only one adds actions). Click it for that extension's actions; one that
needs your draft shows only while the chat box has text, and an action's shortcut (Cmd+E, for
example; Ctrl on Windows and Linux) works while you type. The pill says the action's name while it
runs. If you changed your draft before an action that rewrites it finished, Ghostex asks **Replace
your draft?** (Replace or Keep mine). Undo (Cmd+Z) takes a rewrite back, and so does **Undo** on
the extension's notice when it shows one. The
phone shows the same pill and actions. Installing and allowing extensions: see Extensions, Open In,
and integrations.
A side chat is a separate conversation beside the main one: ask something on the
side without interrupting or derailing the agent's work. Side Chat in the chat
box's More actions puts a Side Chat pill in the chat box (typing `/btw` or `/side`
on its own and pressing Enter does the same); sending a message with the pill, or
typing `/btw <question>` or `/side <question>`, forks the session into a side chat
that starts with that question, even while the main agent is still working. The main agent never sees it. A side chat knows the conversation up to
that point, works in the same folder, and runs with the main session's permissions (never
more), so it asks about exactly what the main session would ask about. It
opens as a tab in the side panel (its own chat screen on the phone), and you can
keep talking in it. Side chats are not sessions in the sidebar: the main chat's
**Side chats** pill, in the strip at the top of the chat box, lists them, and its
dot shows when one is waiting for an answer or an approval (the main session's
sidebar card shows that too). In the pill's menu, or the bar at the top of a side
chat, **Bring back** sends what was said in the side chat to the main session as
one message (a busy agent reads it at its next pause, and a sleeping one is
woken for it), and **Delete**
stops and removes the side chat. A side chat can't start another side chat.
Side chats work with every agent Ghostex can fork: Claude Code, Codex, Grok Build,
Pi, Empryo and Copilot, and in Native chats also OpenCode, Antigravity and Muse
Code. From the CLI: `ghostex side-chat start
"<question>" --session <session>`, `ghostex side-chat list`, `ghostex side-chat
bring-back --session <side chat>` and `ghostex side-chat delete --session <side chat>`.
On the desktop, the left end of that strip shows where a running chat's session
runs: one pill with the computer's icon and the project on its left and the
branch on its right (a fork icon in a worktree). Hover it for the details, headed
by the project and the computer's icon and name (every computer goes by its own
name, the one you're on too, or Cloud Box): the Cloud Box, the worktree, the
branch with its lines changed, uncommitted files, commits ahead and behind, the
pull request, the folder, the agent and its account, and the terminal backend
(zmx, tmux or zellij). Click the project half for the same details, where
clicking a value copies it and the Folder row has Copy path and Open folder. For a chat
on another computer, the monitor button right after the pill opens that computer's screen.
Click the branch half (it ends in a small arrow) to switch the chat's folder to
another branch: it opens the list a new chat's bar opens, with Recent, Local and
Remote branches, a search, and "Create <name> from <current branch>" for a name
no branch has. The folder stays put while this chat's agent or another chat is
working in it (also a chat of another project whose folder is inside the same
checkout), and when it has uncommitted changes Ghostex asks first (Switch
and take them, or Cancel); a card above the chat box says which, and shows
git's own reason when git refuses. The branch on the pill follows the folder
within a second or two, also after a `git switch` in a terminal. A folder that
is on no branch (a detached HEAD) reads "No branch" there, and the list brings
it back onto one. When the strip
is crowded, the other pills drop their labels first, then this pill shortens its
texts and then drops the project. A new chat shows its worktree tray instead.
The phone has the same pill: tap the branch half for the list, and the project
half (or hold either half) for the details.
Claude panels such as `/status` and `/usage` show as clickable tabs, tables and
usage meters instead of terminal text.
Claude Code's permission mode (Full permissions, Auto, Manual, Accept edits or
Plan) is under Mode in the model list: click the model in the chat box and the Mode
row under the models shows the current one; click it, or move down to it with the arrow keys and press Enter, to change it. On the
phone, Mode is the first row of the same list. The chat box itself shows no mode, and the
row follows a mode the agent changes on its own. Full permissions means the agent
won't ask for permission before edits or commands (at your own risk). Claude can
also put itself into Plan mode on its own, for example when a message asks it to
plan something; Ghostex then switches the session straight back to the mode you
had, so only you change it. Plan mode you pick yourself (the Mode list, `/plan`,
or Shift+Tab in the terminal) stays on. When Claude proposes a plan, the plan stays in the
chat as a one-line Plan card: click it to read the whole plan, or use its Copy
and Save to Markdown buttons to keep it. While Claude waits for your answer, the
Ready to code? card below it shows only the choices. In Terminal-based sessions, Claude can
only use Full permissions when it was started with it allowed (Skip permissions in
Settings > Permissions does that for new chats). For a chat started
without it, the Mode menu greys Full permissions out and shows a Restart in Full
permissions when idle switch under it: turn it on and Ghostex restarts Claude in
Full permissions as soon as it has finished what it is doing (at once if it is
idle), on the same conversation, and that chat keeps starting in Full permissions
from then on. While it waits, the Mode row says "Full permissions when idle";
turn the switch off to cancel. Only that chat changes, and only you can turn it
on (agents can't). From the CLI:
`ghostex select-session-chat-model <session> --mode bypass|auto|manual|accept-edits|plan --defer`.
The switch also works on a coordinator: its threads run on their own, so it
restarts between turns. When Claude is idle but its own background tasks
(shells or monitors) hold the restart, the Mode row says how many ("Full
permissions when idle · 2 background tasks running") and a Restart now row under the switch
restarts at once, ending those tasks. A restart that can't happen says why in the
switch's line ("Didn't restart: …").
Codex chats have Mode in the model list too, for what Codex is allowed to do: Ask for
approval (it asks before editing outside the project or using the
internet), Approve for me (an automatic reviewer approves safe actions and only
unsafe ones come to you), Full permissions (the agent won't ask for permission
before edits or commands, at your own risk) or Read Only. The check follows the
mode Codex is in, also when you change it with `/permissions` in the terminal,
and a pick applies to the running session as soon as Codex finishes what it is
doing (at once if it is idle). A session started while the permission level is
Skip permissions starts in Full permissions, and one at Ask for risky things in
Approve for me. Plan mode stays in the options menu.
From the CLI:
`ghostex select-session-chat-model <session> --permissions ask-for-approval|approve-for-me|full-access|read-only --defer`.
`/resume` works from the chat. In Claude Code and Codex chats it opens a Resume a
conversation card listing the agent's own conversations: type to search, Up and
Down move, Enter resumes the highlighted one, Escape cancels, or click a row (tap it
on the phone). The card follows the agent's list as you go, and once you pick, the
chat switches to that conversation. Other agents' pickers and menus that take over
their terminal (and Codex screens the chat can't read) show that part of the terminal
in a card instead. While that card is up it has the chat's keyboard: letters, numbers,
the arrow keys, Enter and Escape go straight to the agent, even if you were typing a
message. Click Return keyboard to chat on the card to type in the chat box again: the
card hides until the agent closes that screen, and nothing is sent to the agent. On
the phone, the card's key buttons send the keys.
A new Claude Code install's first-run setup is answered in the chat too: the
text style, the login method, and Sign in to Claude, where you paste the code the
browser sign-in page shows and press Sign in (Retry appears if the code was wrong).
A new Claude Code's text style question is answered for you with its default, and
while Claude Code isn't signed in on the computer its login step shows Sign in to
Claude Code instead, which signs in with your browser the way a Native chat's card
does; a message you send meanwhile waits and goes out once Claude is set up.
`/login` in a running Claude chat opens the same Sign in to Claude card. Codex's
Sign in with Device Code shows its link and the one-time code to enter in any
browser, handy on a remote computer. Update now on Codex's update prompt has
Ghostex update the copy of Codex your sessions actually run, with the tool that
installed it (mise, npm, pnpm, bun, Homebrew or the official installer, the same
update as Settings > Agents), and restart Codex on the same conversation once it
is idle; the chat shows the update's progress. When Ghostex can't tell which tool
installed that copy, the card says where it is and how to update it. A Native
Codex chat that cannot start because the installed Codex is too old shows Codex
needs an update: Update Codex runs the same update and then starts the chat, and
Try again starts it after you updated Codex yourself. When Codex
quits to the terminal (after `/logout`, or an update Codex ran itself), the chat
says so and offers Restart Codex, which starts it again on the same conversation.
Every Native chat says when its agent isn't signed in. Grok Build's card has Sign
in too (it runs `grok login` on the computer, and your message goes out once you're
signed in). Pi Agent, OMP, OpenCode, Hermes Agent, Kiro CLI, fx and Muse Code sign
in in their own app, so their card says what to run on the computer (Pi and OMP:
run `pi` or `omp` and use `/login`; OpenCode: `opencode auth login`), and Try again
restarts the chat and sends the message that failed once more.
A chat on another computer signs in from wherever you press Sign in: your phone or
your other computer opens the sign-in page itself and takes the code it ends on
(Antigravity, Claude Code). Codex shows a one-time code to enter on its page; if
your ChatGPT workspace has code sign-in turned off, Sign in another way opens
Codex's usual page, and you paste the address its last page tried to load. Adding
a Codex account from another device in Settings > Accounts works the same way.
Ghostex supports OpenCode 2 (version 2.0 or newer); OpenCode 1 is not supported.
OpenCode chats read and send through OpenCode's own background service instead
of its terminal screen, and support streamed replies, reasoning, tool results,
image attachments, questions, permissions, queued prompts, and conversation
rewind. It needs no Ghostex plugin (see Agent Hooks). An OpenCode chat works without
opening its terminal: the first message starts OpenCode's background service
when it is not running and creates the conversation, and the chat keeps reading
and sending after the terminal sleeps or exits. Opening the terminal later shows
the same conversation.
Installing the OpenCode plugin (Settings > Agents > Power User Flags > Use agent hooks) also adds a "ghostex" OpenCode theme with a see-through
background, so OpenCode's terminal shows the window's glass like Claude Code and
Codex, in colours that match Ghostex's light and dark terminal. Ghostex turns it
on only when you have not picked an OpenCode theme yourself; to go back, pick
another theme in OpenCode (Ctrl+P, then Switch theme).
The model picker shows the models available from your OpenCode providers and
their reasoning levels; the mode control selects Build or Plan. Left-click a
model to make it the one new OpenCode chats start on, or right-click to apply it
only to this session. A pick never changes OpenCode's own settings file, so
OpenCode started outside Ghostex keeps its own default; Settings > Agents >
OpenCode's Default model (model and effort) wins over the last pick.
Use `/compact` to summarize the conversation. Forms with conditional fields or
external sign-in steps offer an Open terminal action. Commands:
`ghostex send-session-chat-message`, `ghostex answer-session-chat-prompt`.
Antigravity chats show its replies, its thinking, the commands it runs, the
files it reads and searches, and its file edits with their changes. When
Antigravity asks questions, they appear as a card in the chat: pick options,
write your own answer, or skip a question, and the answer goes to Antigravity
as if you had answered in its terminal. When the screen doesn't show all of
what Antigravity asks to run, its approval card reads **Answer this in the
terminal** and offers only **Terminal view**. That is the case when
Antigravity hides part of a long or multi-line command or of a long change on
its screen, and when its window is too small to show where the request
starts or to show its choices clearly. Autopilot never answers an
approval Antigravity shows on its own screen (a chat that is not Native): it
leaves every one for you.
Mode in the model list switches Antigravity between Default, Accept edits, Auto (edits and safe
commands run without asking) and Plan, and the row always shows the mode
Antigravity is really in. The context meter shows how many tokens Antigravity's
latest step filled; Antigravity does not report its window size, so the meter
shows no percentage. When Antigravity hits a usage quota or rate limit, its chat
shows a quota card with the reset countdown and **Wait for reset**, **Switch model**,
**Terminal view**, and **Dismiss** buttons, while its sidebar row shows a red dot
and countdown until you dismiss it or pick **Wait for reset** (which dismisses
the red dot and automatically continues the session once right after reset); a
coordinator hitting quota also sends one Grok Bot alert when Grok Bot is
connected. Ghostex never switches Antigravity accounts on its own: at a limit the
chat waits for the reset, or you switch model. To see Antigravity's limits, add
Antigravity in Settings > Accounts (below). When Antigravity isn't
signed in, its chat shows Sign in to Antigravity: Sign in opens Google's
sign-in page in the browser on the computer, and your message goes out once
you're signed in. When Google stops a turn until you confirm your account, a
Native Antigravity chat shows **Verify your Google account**: press **Verify
account** to open Google's page in your browser, finish there, then come back
and press **I've verified, continue**, which sends "Continue" for you. Nothing
is sent until you press it.
Commands:
`ghostex send-session-chat-message`,
`ghostex answer-session-chat-prompt`,
`ghostex select-session-chat-model <session> --mode default|accept-edits|auto|plan --defer`.
Sending a message to a sleeping session wakes it. While the agent is still
starting, the message shows in the chat right away and is typed in as soon as
the agent's input box appears. It keeps waiting for as long as the session is
open, even if you close Ghostex, and until it goes out you can edit or delete it
from the buttons under the message. If Claude Code has its settings, a plugin
recommendation, or its background-agents list over the input box, sending closes
it first (a recommendation is declined for now). When Claude Code shows a bug
report or feedback it drafted by itself ("Bug report drafted: …" over its input
box), Ghostex dismisses it as soon as Claude's turn ends and answers "keep" if
Claude then asks whether to turn those drafts off; the draft stays saved for
Claude's own `/feedback`. A question or approval the agent is waiting on still
has to be answered in its card.
ZCode supports chat messages, thinking, tool results, attachments, and imported
conversation history. Install its hooks in Settings > Agents to connect new
conversations and keep activity in sync. ZCode runs in the same terminal, so
you can switch to Terminal for its setup, model menus, and permission prompts.
When ZCode exits, its chat says so and offers Restart ZCode and Open terminal;
Chat View opens for such a session even if ZCode never connected its hooks.
Freebuff supports chat messages, its replies and thinking, tool results, and its
questions: when Freebuff asks a question, it appears as a card in the chat, one
question at a time, and the answer goes to Freebuff as if you had picked it in
its terminal. Freebuff has no hooks, so a new session's chat appears after its
first message; the sidebar still shows it working and done. Its sessions are
named after your first message. Switch to Terminal for sign-in, `/model`, and
Freebuff's other commands and settings. For agents whose models the chat cannot
list, such as Freebuff, the model menu offers Switch model in CLI, which opens
the session's terminal.
DeepSeek Harness chats (its terminal app, `dsh-tui`) show your messages, its
replies and thinking, and the tools it runs with their results, and they can be
exported like any other chat. DeepSeek Harness saves each step when it finishes,
so the chat fills in step by step rather than word by word. It has no hooks, so
a new session's chat appears after its first message; the sidebar still shows it
working and done. The model menu lists DeepSeek's models for both ways of
signing in (your API key, or your DeepSeek account under DeepSeek account) with
the reasoning levels Off, Low, High and Max; picking one types its `/model` and
`/effort` into the session. Sign-in (`DEEPSEEK_API_KEY`, or `/auth login
deepseek-account` in its terminal), its Claude and Codex kernels, and its other
commands and settings stay in the terminal; a session running the Claude or
Codex kernel shows no chat. Until you finish DeepSeek Harness's first-run guide
once (in its terminal), each new session opens on that guide, and a chat message
waits until you finish or skip it.
Command Code chats show your messages, its replies and thinking, the tools it
runs with their results and pictures, and its compaction summaries, and they can
be exported like any other chat. A new session's chat opens right away and takes
your first message; the conversation shows in it once Command Code has written
it, which it does with its first reply, and a woken session resumes the same
conversation. Ghostex's hooks for Command Code tell it which conversation a
session is in. Without them, a second session in the same folder as an idle one
that already has a conversation may show an empty chat until the first one is
used again, and after `/clear` the chat stays on the old conversation; install
its hooks in Settings > Agents to fix both. The model pill shows the model and
reasoning effort Command Code is running; its menu lists the models of your
Command Code plan and the efforts the chosen model offers, and a pick types
`/model` and `/effort` into the session (Command Code saves them as its defaults
too). Mode in the model list switches between Default, Accept edits, Plan and Bypass;
Don't-ask can only be chosen when Command Code starts. Only you, from Ghostex on
your computer or phone, can pick Accept edits or Bypass or send `/mode` in the
chat; an agent can pick Default or Plan. Its questions, plan reviews, permission
prompts and its other commands and settings stay in the terminal.
GitHub Copilot chats show its replies, the commands it runs, the files it reads,
creates and edits with their changes, and its thinking when the model shares it.
When Copilot asks for approval (in Manual Approval mode), the request appears as
a card in the chat with Copilot's own choices; Yes and "don't ask again" answer
from the card, and No stops the turn so you can tell Copilot what to do instead.
Its `ask_user` questions appear as a question card: pick an option or write your
own answer. While Copilot waits on either, the sidebar shows the session needs
you, and a finished turn shows done. Stop really ends the turn, including a
shell command it is running. Mode in the model list switches Copilot between
Interactive, Plan and Autopilot; the model pill shows the model Copilot reports
(Auto and the model it routed to), and the model is changed in the CLI with
`/model`, since which models you can pick depends on your Copilot plan. The `/`
menu lists your Copilot skills and Copilot's own commands; skills run as
`/skill-name`. Sleeping and waking a Copilot session, Full Reload and Fork
keep the same conversation.
Grok Build chats show the same cards. When Grok asks for permission (any mode
but Full permissions, which Grok starts in while the permission level is Skip
permissions), the request appears as a card naming the
command, with Grok's own choices: Yes, proceed (Cmd+Enter), always approve, No
(Esc) and never allow. Its questions appear as a question card: pick one or more
options or write your own answer. Stop and Interrupt & Send really end the
running turn, including a shell command. Mode in the model list switches Grok between
Default, Plan, Auto review and Full permissions, the context meter shows how full
Grok's context window is, and Fork starts a copy of the conversation in a new
session. Picking a model in the chat also makes it Grok's default for new
sessions, because Grok saves every model switch.
When OMP asks to approve a tool call, the request appears as a card with OMP's
own choices (Approve, Approve for this session when OMP offers it, Deny); click
one to answer. Once you start typing in OMP's terminal, OMP turns the request
into "Deny and send message", and the chat shows that as a terminal card that
passes your keys to OMP.
A message you send to OMP or Pi while it works steers it, the way Enter does in
its own terminal: the agent reads it at its next step, after the command it is
running. To have it wait until the agent finishes its turn instead (OMP's and
Pi's "After yield"), set **Messages sent while it works** to After yield in the
row of OMP, Pi or any agent that works like them in Settings > Agents (it shows
with the page's Power User Flags, on Experience > Advanced); one
setting covers all of them. Settings key: `piMessagesWhileWorking`.
Empryo chats show your messages as you typed them (without the repository map
Empryo adds for its model), its replies and thinking, and the tools it runs with
their results, and they can be exported like any other chat. Empryo saves a
reply when the turn ends, and on longer turns sometimes a progress snapshot while
it works, so the chat fills in step by step rather than word by word, with the
working card shown until the turn ends. One Ghostex session follows one Empryo
tab, the tab of your latest message; Empryo's other tabs show only in its
terminal.
Messages sent from the chat (or with `ghostex send-message`) go into Empryo's
input box. While Empryo is working, a message is queued as its own turn after
the current one, the way Alt+Q queues in Empryo, instead of steering the
running turn. Multi-line messages arrive whole, typed line by line, so Empryo
never picks up an image from your clipboard with them. When Empryo asks a
question, it appears as a card in the chat; pick an option or type your own
answer for its Other row. When Empryo asks for
permission (a web page, files outside the project, a risky command), the card
offers its Allow and Deny choices. A repository whose `.empryo/config.json`
Empryo ignores until you trust it shows a card with a Trust button, which runs
`/trust`; Empryo applies that config after a restart. Cards also explain when
Empryo has no model to use and when its provider rate-limits a turn. Slash
commands sent from the chat show in it with what they printed. Commands that
open an Empryo panel (`/router`, `/models`, `/settings` and the like) show a card
while the panel is open, with Close panel and Terminal View; a message sent from
the chat closes the panel first. The Ghostex phone app opens Empryo sessions in
chat too, with the same cards, and offers Fork and Make Coordinator on them.
The chat box always has two rows: your text on top, and below it the model with
its effort on the left and the round ••• (More actions) and microphone buttons
and Send on the right. In a Terminal-based chat the Terminal View button sits
between ••• and the microphone, unless your settings keep it in •••. The box
grows with a longer message up to about a third of the chat, then scrolls. Scrolling the chat never changes the
box's size. From four lines a Maximize button shows at the text's top right
corner, unless your settings keep it in •••. While the message is longer than three lines, the Inbox above the box
folds to its bar, which keeps its count, and opens again when you send.
Right-to-left languages (Arabic, Hebrew, Persian and the like) work in the chat
box and the transcript: a line that starts in one of them is right-aligned and
reads right to left, like a web text box, and the arrow keys follow its reading
direction; lines in left-to-right languages stay as they are.
Hex colors (#RRGGBB, #RRGGBBAA, and the short #RGB and #RGBA when they contain a letter, such as #fa0) in messages, inline code, and tables have a small rounded color swatch
beside the value on desktop, web and the phone; an all-digit number such as #1234 is not a color and stays plain text (or links to the project's GitHub issue). Copying keeps the original text.
Mermaid diagrams an agent writes (a ```mermaid block) are drawn as diagrams in
the desktop and mobile chats once the block is complete. Source switches to the
diagram's text and Copy copies it. On desktop, the expand button opens a larger
view you can zoom and pan. The web chat shows the diagram's source.

Ghostex has three names for what agents show in the chat. **Ghostex visuals**
(gx visuals) are charts, tables, stat tiles, and short text layouts drawn right
in the chat, in the chat's own colors on desktop, web, and mobile. A **Ghostex
form** (gx form) is questions asked as a form in the chat. A **Live page**
is an HTML page the agent publishes, for things a chart can't show, such as a
UI mockup, a comparison or a small interactive tool. Ask for them by name
("give me a Live page for this", "ask me in a gx form", "show it as gx
visuals"); agents still understand the older words Ghostex page, gx page,
inline HTML, inline questions and inline graphs. **Boosts** ask for these, and more, in one click. The Boost pill at the right
of the strip on top of the chat box opens one list of them in sections: Show (Live page; Chart it, a Live page of charts and tables;
Options, a Live page of real options side by side with a question for each kind of choice;
Map it, Ask me in a form), Actions (Browser use, where the agent works on
websites in your own signed-in Chrome with OpenCode Browse, which you set up yourself from
Settings > Browser Use (see OpenCode Browse below); Computer use, where it drives your desktop apps itself with Cua
Driver (it reads the screen for each step, often with a screenshot, so it uses many more tokens
than usual); Embedded Browser use, where it drives pages in Ghostex's own browser; Fix and prove, where the agent reproduces
the problem first, then shows the same screenshot or test passing after its fix (it took the
place of Show screenshots, whose pill still works); Second opinion, where an agent on another
model checks the answer and, when code changed, reviews the diff), Work (Triage,
which puts issues, pull requests, tickets and messages on one Live page in Requests and Messages
sections, with a decision per item. Messages since the last successful read are grouped by urgency
with suggested replies and a note box; Image Gen, which tells the agent to generate or edit images with `ghostex media image` or `ghostex media edit` using the Main and Secondary fallback defaults and spend limits set on your Media Gen page; Video Gen, which tells the agent to generate video clips with `ghostex media video`, always showing priced OpenRouter, fal.ai, and Google AI Studio options instead of guessing and respecting your spend guardrails; Plan with workers (a hands-off Coordinator with Inbox, work board and structured reports); Lead (stay hands-on in this chat, discuss freely, and spin up cross-harness worker agents with `ghostex lead`; worker results, approvals, secret cards and Live pages route back to the lead chat while workers nest collapsed under the lead in the sidebar); Swarm, which asks for target
computers, models and parallelism in a form, tracks each item in requirement files and a
tracker, and runs parallel worktree pull requests while watching machine load; Auto balance,
which spreads threads across reachable computers by picking the least busy one; Try
it in a worktree; Ship it, which commits the work on a branch,
pushes it and opens a pull request, never merging it; Save to Docs; Steps for me, which lists
what only you can do under Needs you; Add to Pings, which files a Ping about the
message with context and a Done button or choices; Inbox it!, where the agent answers on your Needs you
list instead of in the chat: your ask and its answer arrive as one to-do with Done (or
choices), which Details opens in full; Schedule it, which saves the job as an automation that
runs once later or on repeat and reports back, changed or stopped in All Automations; Tell me
when done) and Custom, your own. Typing in the Filter Boosts field at the top of the
menu (it has the keyboard when the menu opens) keeps only the Boosts whose name or
description has every word typed, across all sections; Up and Down move through them,
Enter adds the highlighted one, and Escape empties the field, then closes the menu. The
chips at the bottom of the menu jump to a section, and Edit… beside them opens Settings > Boosts. Pointing at a Boost shows a small
preview of what comes back, with its whole description. You can also type `*` at the start of a word in the chat box
to pick one, your own Boosts included (`*ch` finds Chart it; a space right after the `*` closes the list, so lists
and sums type as before). A pick adds a Boost pill
to your message; pick it again, or delete the pill, to take it out. A Boost lasts that
one message. Point at the pill in the chat box to read the instruction the agent gets.
Double-click it to turn it into that instruction as ordinary text you can edit for this
message only (the agent then gets your text instead of the Boost, and the saved Boost stays as
it was); Cmd+Z (Ctrl+Z on Windows and Linux) right after turns it back into the pill.
Right-click the pill for Expand (the same as a double-click), Edit Boost (opens that Boost in
Settings > Boosts to change it for every message) and Remove. Settings > Boosts turns Boosts on or off,
edits or resets the instruction of every Boost, and adds, edits, reorders and deletes
your own Boosts; select words in one of your own messages or in the chat box and choose Save as Boost (on
the small bar by the selection, or in the right-click menu) to start one from them (the agent's replies don't offer it). All of it is kept for every chat and device that
uses this computer, and Settings > Sync > Boosts (on by default) carries your own Boosts and
edited prompts to your other computers, so * offers them in every chat. `ghostex visual boosts` lists them, and `ghostex visual boosts reset <id>`
resets one (`on` or `off` shows or hides Boosts).

Triage asks which sources to use the first time you run it without naming any. It remembers
your picks on this computer across chats. Try `*Triage github` or `*Triage all except slack`
to override them for one run. Say “from now on only GitHub” to replace the saved picks.
Triage leaves one connection Ping per missing source and continues with what it can reach.
Each Triage card starts with who posted it: their picture, name, how they relate to the project,
how many issues they opened before, when it was opened, and the Ghostex version and OS they report.
Under it comes one plain sentence on what they hit; a Details fold holds their pictures and
files, fixes or duplicates that may already cover it, the version gap, interest, and who owes
the next reply.
Old Triage messages pills open as Triage. Edited Triage messages instructions appear at
the end of the Triage prompt, after your Triage requests edit or Ghostex's Triage prompt.
You can edit the combined prompt or reset it from Settings > Boosts.

Run `ghostex visual boosts triage-sources get --json` to see the saved picks and last-read
times, or `ghostex visual boosts triage-sources set github gmail slack` to replace the picks.
Triage uses `ghostex visual boosts triage-sources mark-read <app> <unix-seconds>` after a
successful read. Last-read times are tracked separately for each workspace and message source.

For a Live page the chat shows a card with a small preview
picture of the page, the same on desktop, web, and mobile. Pages share one
look: a soft dusk backdrop in dark mode (a soft dawn in light) with frosted
glass cards and choices. The picture is taken
the first time you open the page in the Ghostex desktop app (and again after you
answer it); until then the card shows the page's file name. On desktop the card opens
the page where Open Live pages in (Settings > Chat > Power User Flags) says: Popup (the default), a
floating window over the chat; Files, a page tab in the Files view, whose header
can open it in your browser or close it; or System browser, your default web
browser. To open one page somewhere else just this once, right-click its card (or use
the card's ⋯): **Open in External Browser** shows while Settings > Browser > Open links
in is the Internal Browser, and **Open in Internal Browser** while it is the System
Default Browser. The setting stays as it is.
The popup hides, still open, when you click outside it or press its Hide
button: a pill in the row above the chat box (the page's title and how many of its
questions you answered, for example 3/16) brings it back as you left it, and the x that
shows when you point at the pill closes it. To keep the popup up while you click
around and work in other threads, turn on the Keep open pin among its round
buttons: clicks in Ghostex then leave it where it is, and Hide, the x and Escape
still put it away. Ghostex remembers the pin for every page you open after, in
any project and on your other computers. Cmd+F (Ctrl+F on Windows and Linux) finds
text in the page, as in the Browser: Enter and Shift+Enter go to the next and previous
match, and Escape closes the find bar. Your answers reach the agent the same way
from all three, and the picture viewer and the remembered scroll position below work in all three.
Press **Play** on a Live page to watch in place. Ghostex keeps recordings
separate from the page. You can jump ahead when the source supports seeking.
A shared link gives visitors the same access to the recording as to the page.
A video from another website loads from that site when you press Play.
If the popup can’t play it, **Open in browser** opens the full Live page.
**Open in video player** opens just the video. If the player needs a download,
Ghostex asks first and shows the size when available.
In the popup, sending your answers and Seen close the page at once: Ghostex sends your answers in the
background and shows a small row at the bottom of the sidebar until they arrive, even after a
restart. If they can't be sent, the row says so (point at it for the reason) with Retry and
Dismiss. On the phone the page closes at once too and sends in the background.
A page that links to other pages the agent wrote beside it (a cover page and its decks) opens
each one in place when you click it, also for an agent on another computer. A page opened
that way answers to the agent that sent the cover: your answers and replies reach it,
and the page waits in the list above the chat box once you opened it, until you answer it or
mark it seen. Opened from Files instead, a page no agent published stays read-only. A
page with no questions (a report or a mockup to look at) waits for you too: it
ends with a "Reply about this page" box and a Seen button (which switches
to Send to agent once you type a reply), and until you
press it the page sits under **Statuses** in the list above the chat box (never in
the pink "need you" count). Pressing Seen with no reply
marks the page read and clears it from the list without sending a message to the
agent; typing a reply sends your reply and marks the page seen, and its card then
says Seen. Pages an agent showed before this came in don't wait. In that list,
a page's row has **Seen** in its ⋯ menu (on the phone, swipe the row), which does
the same without opening it, and **Mark everything as read** in the Inbox
header's ⋯ marks every such page seen at once; either way the agent hears it with
your next message and the page stays in the chat box's Resources pill. Mark
everything as read shows a small toast just above the Inbox with **Undo**
for 8 seconds; a row
marked Seen moves to Recent, where **Mark as unread** brings it back. When
an agent shows a newer version of the same file, the older cards say Replaced
and stop counting in every chat that shows them: the newest card is the page.
An agent can also retire a page it replaced or no longer needs, with its
questions, using `ghostex page retire` (`ghostex page --help`): it stops waiting
in every chat that shows it, so it no longer keeps that chat's Needs you or
holds up clearing its conversation. A page with
questions shows "N of M answered" in its send bar: at the top on a computer, across
from the window's round buttons (at the end of a long page, Submit is also right there
under the last answer), and flat on the bottom edge on a phone, right above the
keyboard while you type, so one tap on Submit sends (it
reads "N suggested" until you change something, then "1 answered · 21 suggested",
counting the cards you touched yourself and the suggested picks you kept above
them, and turns green once you have answered every question; the page's Inbox row
counts the same), along with **Ask for changes** beside Skip all and Submit.
In a narrow window, what does not fit moves into the ⋯ menu.
You can also pick **Ask for changes…** (to send a note with your picks so far so the
agent publishes a replacement in its place) or **Withdraw page** (to take the page
back immediately with a 10-second Undo before telling the agent) from the Inbox row's
⋯ menu or the Live page's ⋯ menu. In the
floating window, clicking outside it, its Hide button beside the close button,
a link in it that opens in the app's browser, or opening another page puts the
page aside instead of closing it. A hidden page keeps running: its pill in
the row above the chat box shows its title and how many of its questions you
answered, and clicking the pill brings the page back where it was, at
its size, scrolled where you left it, with your picks and notes as they were.
Pointing at the pill shows a small x that closes the page for good; what you
picked stays saved with the page, so its card opens it again with your answers.
Escape and the close button close it for good too, and so does sending its
answers. Its header can open the page in your browser instead. Clicking a picture in the page opens it in a
viewer inside the page, styled like the chat's image viewer: click or scroll to
zoom, drag to pan, use the arrows near the edges (or the Left and Right keys) to
step through the page's pictures, and Escape, the close button or a click beside
the picture to close the viewer (the window stays open). Its buttons zoom, copy
the picture, and open a picture from the web in your browser; a picture inside
the page itself can't be saved from there. A page you reopen comes back where
you left it scrolled, even after Ghostex restarts, and when the agent changes
the page's file while the window is open, a Refresh button at the top right
reloads it. On mobile the card opens
the page full screen over the chat. Tapping a picture in it opens the chat's
image viewer over the page (swipe or use the arrows to step through the page's
pictures), the Close button at the top closes it, and Android's back closes it
only when pressed twice within two seconds. It also comes back where you left
it scrolled, and shows Refresh when the agent changes the page's file. A page
the agent publishes for the browser opens in the browser on desktop, and pages
on web open in the browser. Every page is fitted to a phone's width: side-by-side
columns stack, small pills stay on one line, and a mockup wider than the screen
scrolls sideways inside its own box instead of shrinking the whole page.
Agents do this when you ask for a Live page, a Ghostex form or Ghostex visuals
in your prompt or your instructions (or a Boost asks for one), and there is
nothing to install. Otherwise they answer in the chat, long reports and findings
included. Coordinators are the exception: they put reports in your Inbox or on
a Live page without being asked. Pages open in a sandbox and can't reach your
computer's files or Ghostex.
When the agent needs your decisions, it asks them in a Ghostex form on desktop,
web, and mobile. In the chat a waiting form is one line (its title, how many
questions and its state); click it, or its Answer in the Inbox, to open the form
floating above the chat: every question at once, with choices you click
and a box below them where you can add a note or type your own answer. Recommended
options start picked so you can send them as they are; typing in the box without
picking a choice sends your text as an "Other" answer, and you can leave any question
blank or click a choice again to clear it. A question you leave blank is sent to the agent as skipped, so it moves on
without asking again, and Skip all sends with every question marked skipped (asking first whenever you have picks or notes, with no keyboard shortcut and without wiping your picks or text on the page). A
form with more than one question also ends with an optional notes box
for anything else you want the agent to know, and every Live page with questions ends
with an "Anything else?" box just above its **Submit** button (**Send to agent** once
you have typed something), whatever the agent wrote.
Recommended answers start picked, and one press of that button sends them as they are;
they are never sent until you press it.
On a Live page with five or more questions every card also has **Send this one**: it sends
only that card, so the agent can start on it while you go through the rest. For five
seconds you can press **Unsend**; then the card folds to one line that says Sent, then
Working with a link to the thread that does it, then Finished with a link to the result.
Until it is finished, **Change** on that line opens the card again and tells the agent what
is different. Cards
whose answers belong together go together (**Send both**). Submit then sends only the
cards you have not sent, and the page keeps its one row in the Inbox ("1 of 22 sent"). You
can paste a picture (a screenshot or a copied image) into any note or text
box, in a Ghostex form or page: it shows as an Image #1 pill (as a
thumbnail you can remove in a page's "Anything else?" box) and goes to the
agent with your answers, so it can open it. Send (or Ctrl+Enter, Cmd+Enter
on macOS, from anywhere in the form or page) delivers your answers to the agent
as a message; the chat shows them as a card, and the form then reads Answered.
Answers from Ghostex forms and Live pages send like normal chat messages; a busy
agent receives them after its current tool call when supported. Set
**Send form answers** to After the turn (Settings > Chat > Power User Flags,
`chatAnswersWaitForIdle`; Right away by default) to queue them until the turn ends.
A queued card says what it waits for, and Remove takes your answers back so the
form can be answered again. If a card or message left the queue but the
conversation never shows it, it says so instead of spinning, and Remove clears
it. When an agent writes its questions slightly off (a bare list of questions, a
single question on its own, trailing commas or curly quotes), the chat still shows
them as a form. A block it truly can't read shows "These questions could not be
shown" with the reason, and once that turn ends Ghostex asks the agent, once, to
send those questions again in the right shape, so you never have to paste the
error back; the broken card goes away when the new form arrives. Questions that need a picture,
such as choosing between two mockups, come as a Live page instead, where you can
also pick an option right at its mockup with the Pick button at the right end of its title. When a
page lists items and asks which ones, each item has its own checkbox (a round one when you pick
one) and a Note right on its row, a long item folds behind Show more, and the question under the
list shows only what you picked and its note box. A
page works the same way: its card reads Answered once you send, and opening it
again shows what you sent. The desktop's floating page window, a form's popup (the work dock's Open, the Resources
list) and the phone's page and form sheet fade out and close once your answers are
sent, and stay open on your answers with the error if they could not be; in the Files view or your browser the page stays open. Until you send,
what you picked and typed is kept, in a form and on a page alike, even when
you close the page or the chat, switch sessions, restart, or lose the connection
to the page's computer for a while. Forms and pages that
still wait for your answers are listed in the Inbox above the chat box (desktop, web
and mobile); on the computer, Next Waiting Page or Question (Ctrl+Option+N on macOS,
Ctrl+Alt+Shift+N on Windows and Linux) steps through them. A question stops counting once the agent asks the same tag
again in a later form or page, or withdraws it. Question tags the agent writes
in its messages, such as Q3, are always links to the form or page that asked
them, answered or not, drawn as small outlined tags that show where each
question stands: pink with a ? while it still waits for your answer, green
with a check once you answered it, grey once you skipped it, and grey and
struck through once the agent withdrew it. You can also answer by typing it in
the chat after the question was asked: a line that starts with the tag and
then the answer ("Q12: yes", "Q13 = B", "Q14B", "Q15 skip"; several on one line
between commas) answers that question everywhere, so it leaves the Inbox, the
sidebar's question dot and the coordinator board, and its tag turns green. A
form is answered once you have typed an answer for each of its questions.
Quoted lines and a tag followed by other words ("Q12 what does it mean?")
answer nothing. When you answer a question some other way, by doing what it
asked, the agent withdraws it so it stops counting as open. Settings: `chatPageOpenTarget` (`popup`,
`files` or `system-browser`), `chatPageKeepOpen` (the popup's Keep open pin), `chatPageZoomLevel` (the zoom every
popup opens at: the last one you set with Cmd/Ctrl + = - 0 on the keyboard) and
(in the page's Power User Flags) `chatSendOnPick`, which makes picking an answer send a
card that asks a single choice question right away, without Send answers
(off by default; cards with several questions, multiple choice, Other or text
answers still wait for Send). Commands:
`ghostex show <file.html>`
publishes a page and prints the block that shows its card, which opens where
Open Live pages in says (`--computer <name>` takes the file from a connected
computer, so a coordinator shows a page its thread there wrote; a page a
coordinator's thread shows anyway appears in the coordinator's Inbox as the
coordinator's own page, never as "Input needed"); `ghostex page retire <page>` takes back a page the
agent replaced (a page holding answers the reader has not sent stays in their
Inbox; `--discard-answers` retires it anyway and drops them). Opening a page's HTML file itself (from the Files
view, a file link in the chat, Open in browser, or the phone) shows it styled
the same way: it answers to the chat that published that file, or, when no
agent sent it, opens read-only with a note saying so. Other HTML files open as
written. And
`ghostex visual check <file.json>` draws a Ghostex visual to an image, or lists a
Ghostex form's questions (and names anything to write the standard way), so the
agent can check it before replying;
`ghostex visual check <file.html>` opens a page in Chrome at 360, 600, 900 and
1280px wide, and again with large text (130%) on a phone and a foldable, saves
a screenshot of each and lists anything that overflows its box, is cut off or
is drawn over other text, by its CSS selector (`--width N` and
`--text-scale 130` check one size; Ghostex starts Chrome itself, so this works
for an agent in a sandbox too); it also fails a question asked under
pictures that has no Pick buttons. `ghostex visual build <spec.json>` writes an
options or report page from a short spec (each option's picture, pros and cons,
numbers and which one is recommended), with the Pick buttons, the Recommended
mark and each question under its options already right; `ghostex visual build
--example` prints a spec to start from. A status spec (`--example status`)
writes a status page: a title that says the outcome, a one-line summary, a row
of chips, a few short points and what is left, without the full report (it
stays in the chat, for when you ask). When a coordinator or its thread ends a long reply with no page,
Ghostex builds the same kind of page from the reply itself, and shows it only
when it passes the same checks as `ghostex show` (its text shows, nothing
overflows, and its title says what happened rather than the session's name).
The reader switches a page between Dark
and Light in the ⋯ menu of the floating page window, of the Files view's page
header, and of the phone's page sheet (in a browser, the switch stays beside
the page's title).

**Exported pages.** Any Live page can go to someone who doesn't use Ghostex.
Choose Export page in the ⋯ menu at the top right of the page's card in the chat,
or in the ⋯ menu at the top of the floating page window, and your browser downloads the exported page: one
HTML file with the page, its mockups and its questions, in the same look (light
and dark), that opens in any browser and needs nothing else. Attach it to an
email, a chat or an issue. The person answers it there (choices, Pick buttons,
notes and "Anything else?" all work, and what they pick is kept if they close and
reopen the file), and the Send button reads Export answers: it shows their
answers as JSON, with Copy and Download .json, for them to send back to you.
To give those answers to the agent, drop the .json file on the chat box,
paste its text there and press Enter, or pick it with Import answers in the
page window's ⋯ menu: the agent gets them the same way as answers
sent from the page itself, and the page's card reads Answered. The answers go to
the chat that published the page, even if you drop them in another chat, and
answers from several people each reach the agent; answers to a page from another
computer go to the chat you drop them in, under the page's title. Pictures can't
be pasted into an exported page. On the phone, a page's card has Export and
Import answers, and the page sheet has an Export button: Export shares the file
on an iPhone and saves it in a folder you pick on Android, and pasting the
answers into the chat box and sending works there too. The floating page
window's ⋯ menu also holds Open in browser. Command: `ghostex visual export <file.html or
page id> [--out <file.html>]` writes the same file.

Use Cmd+P (Recent Sessions) to jump between chats across projects, or
Cmd+[ and Cmd+] to go back and forward through visited sessions, the same keys
Chrome uses (Ctrl+Alt+Shift+[ and Ctrl+Alt+Shift+] on Windows and Linux).
On Windows and macOS, the mouse Back/Forward buttons follow the same visited
sessions and projects as the header arrows. Inside Settings, they move through
the pages you visited since opening Settings and restore each page's scroll
position. Choosing a new page after going back replaces the forward history.
Recently visited chats show their loaded messages while catching up with the
agent. On desktop, returning to a recently visited chat also restores its account
badge, context usage, and status line while their values refresh. The status
line appears as soon as its values are available, including on the first visit.
Each chat remembers your reading position, expanded tool cards, and
composer cursor. Older messages load as needed when returning to a place in
the conversation's history. Shortcuts: `openSessionSearchPalette`,
`navigateHistoryBack`, `navigateHistoryForward`.

The status line under the chat box is a built-in extension, Chat Status Line,
off by default for everyone (also for people who saw the line before it became
an extension): turn it on in Settings > Extensions > Built-in. While it is off
the chat box has no line under it, on this computer and in Ghostex in a browser
connected to it; what you pinned is kept for when you turn it back on. While it
is on, it shows the 5h limit, the 7d limit and Context used until you pin
something else (Cursor shows Context used; Hermes Context used, Cost, Tokens and
Session time; Pi Context used, Cost and Tokens). To change it, star items in
Customize session details (the button at the bottom of the Session details
panel); hover the status line and click the pen after its last item to open it
again. Its More group, folded at first, holds what Ghostex already shows
elsewhere (Model, Thinking, Session title, Repository, Folder, Branch, Pull
request, Lines changed, the agent's version) and the agent's own settings
(Agent, Output style, Provider, Sandbox, Approval policy, Parent thread,
Worktree, Max Mode, Auto-run); none of them is pinned unless you pin it, and
pins of them made before this change were removed once. Every other chat agent
(Freebuff, OMP, Grok Build, Antigravity, OpenCode, ZCode) has only rows Ghostex
already shows, so it has no status line. A line whose pinned items this agent
never reports takes no room. Your own pins are never overwritten otherwise. The
phone shows the line
the chat's computer shows: what you pinned in the Ghostex app on that computer,
for each agent, picked up when a chat opens or catches up. The phone's own pins
are used only with a computer that has no Ghostex app or runs an older Ghostex.
Reset to recommended returns to the pins above.
Items without a value are hidden until their data is available again;
your starred selections stay saved. Wrapped rows are centered and balanced where
space allows, with separators only between items on the same row.
To show something of your own in a Claude chat's status line (the account
you run on, a badge your terminal status line prints), turn on Advanced in
Settings > Experience, turn on Settings > Agents > Claude Code > Chat > Run a
status line command, type the command in Status line command and press Save (or
Enter; Escape puts back the saved one), then pin Status command in Customize
session details. The command runs like a Claude Code statusLine command, in the
agent's own environment with Claude's status JSON on stdin, after Claude updates
its status line, at most once every 5 seconds per chat; its first line shows,
up to 120 characters. Its colours (the 16 terminal colours, 256-colour and RGB),
background colours, bold, dim, italic and underline show as the command prints
them; the 16 terminal colours follow the chat's light or dark theme, and other
terminal codes are removed. The phone shows the line without colours. It gets
1.5 seconds: a command still running then is stopped, with everything it
started, and shows nothing, as does one that fails or prints nothing. Only you
can turn the switch on or change the command, in Ghostex's Settings window; an
agent or the phone can turn it off. Settings keys: `chatStatusLineCommandEnabled`,
`chatStatusLineCommand`.
To make the whole status line bigger or smaller, set Settings > Chat Box > Power User Flags > Chat Status
Line text size (9 to 20 pixels, 11 by default, before Chat zoom); the row grows
with it. It shows while the Chat Status Line is on. Settings key:
`chatStatusLineFontSize`.

Codex can ask questions while it keeps working. These appear above the composer,
so you can keep writing your next message. Choose a suggested answer or write
your own, then press Enter or Send answer; Shift+Enter adds a new line, and
selecting an option alone sends nothing. An orange dot followed by a pink dot on
the session, in the sidebar and in the phone's session list, means the agent is
working and has an unanswered question. The dot
stays visible until you answer or skip, even while that chat is focused; if the
agent finishes first, the pink attention dot remains.
Use the arrows to move between questions, collapse the panel to answer later,
or Skip a question without interrupting the agent.
Unsent answers and selected options in question cards are saved on this computer
as you edit, so switching sessions or reopening Chat keeps them with their question.
Sending an answer or explicitly dismissing its question clears that saved answer;
a failed send keeps it available to retry.
Paste images into an answer to add numbered image references and the same
clickable thumbnails as the composer. The references stay with the saved answer.

Press Ctrl+Shift+Down to scroll the focused chat to the bottom, including while
typing. When you scroll up, a round down-arrow button (Scroll to bottom) floats at
the right of the conversation's bottom edge, just above the Inbox (or the chat box
when there is no Inbox), so it never moves the pills. On desktop
and web, hover it to see its name and your current shortcut; mobile shows the button
without a keyboard shortcut. Both stop any
ongoing scroll momentum so the conversation settles at the bottom. This takes
priority over paragraph selection or adding a cursor in the composer; rebind or
clear Scroll Chat to Bottom in Settings > Hotkeys (`scrollChatToBottom`).
On desktop and web, a chat with two or more of your messages has a minimap down its
right side: one dash per message you sent, shown while the pointer is over that edge.
Click a dash to jump to that message, or hover it to preview it. The arrows above and
below the dashes step to the previous or next of your messages. The Previous Prompt and
Next Prompt hotkeys do the same and have no key until you set one in Settings > Hotkeys
(`previousChatPrompt`, `nextChatPrompt`). The phone has no minimap.
On mobile, choose Codex models and effort directly from the chat box dropdowns,
including before sending the first message in a new draft. Model, effort, and mode choices wait until the agent can apply
them. The connected computer needs a Ghostex version with
`ghostex select-session-chat-model <selector> --model <model> --effort <effort> --defer --json`;
the same command accepts `--mode <mode>` and `--fast-mode on|off`.
Claude's default-effort pricing notice also appears in chat with its original
explanation and choices, so you can keep the current effort or switch to the
recommended effort there without opening Terminal.
Claude's `/effort` slider shows in chat as a card: click a level to move it, Turn
Ultracode on or Turn Ultracode off flips Claude's Ultracode switch, Use for this
session applies the choice to this session only, and Save as default keeps it for new
sessions. A Claude session started on an effort level (Low to Max) starts with
Ultracode off even when Claude's own settings turn it on; pick Ultracode as the
effort to start in it.
Escape interrupts the agent. While the agent is working, the first Escape shows
"Press Escape again to interrupt" at the bottom of the chat, and a second Escape
within 2 seconds interrupts; Settings > Chat Box > Power User Flags > Interrupt with: One Escape
makes the first Escape interrupt (`sessionChatConfirmEscapeInterrupt`; Two Escapes
by default). After an interrupt, a red "Agent was interrupted" notice shows
in the same place for 2 seconds. If the agent is still working 10 seconds after
Stop, an "Agent not responding" card shows above the chat box with Keep waiting
and Force stop. Force stop ends the agent and everything it started, the way the
sidebar's Sleep does, without closing the chat; your next message starts it again
on the same conversation. If a Claude message is cancelled before it is
accepted, its text returns to the chat composer for editing. Rewind to here
also returns the selected text when the message was never accepted, keeping
anything already in the composer (`ghostex interrupt-session-chat <session>`).
To stop the agent and send a new message at once, press Ctrl+Enter in the chat box
(on every platform while Enter sends, and on macOS in both modes; on Linux and Windows when Settings > Chat Box > Send with is set to Ctrl+Enter, Ctrl+Enter sends normally and Ctrl+Shift+Enter interrupts and sends), or choose Interrupt & Send in Send's popup; on the phone, hold Send and choose Interrupt & Send
(the same menu has Compact & Send). Settings > Chat Box > Send with (`chatEnterSends`, synced across your computers) switches between Enter to send (the default, Shift+Enter adds a new line) and Cmd+Enter (Ctrl+Enter on Linux and Windows) to send while Enter adds a new line. It is offered while the agent is working; Send's popup opens over the chat box when you point at Send with words in the box, or when you right-click Send: Send (Enter or Cmd+Enter/Ctrl+Enter), Queue (Tab), Interrupt & Send (Ctrl+Enter, or Ctrl+Shift+Enter on Linux/Windows when Ctrl+Enter sends) and Compact & Send (Option+Enter, Alt+Enter on Windows and Linux), each dimmed while it can't run; Escape or a click elsewhere closes it. Claude Code stops its turn and
takes the message the way its own Ctrl+Enter does, and other agents are stopped as
with Escape before the message is sent. While the agent is idle, Ctrl+Enter just sends.
Codex rewind goes back to before the selected prompt in the same conversation,
leaves files as they are, and returns that prompt for editing. If the chat cannot reconnect after the rewind,
choose Retry synchronization in the dialog to reconnect without rewinding again
(`ghostex rewind-session-chat <session> --message-id <message-id>` retries the same pending target).
Sending in a new chat shows your message immediately in the conversation while
Ghostex waits for the agent to be ready. It appears once, with a spinner beside the
bubble's bottom-left corner while it waits; you can retry or remove it if delivery fails.
A message sent while the agent is still working shows a play button there instead:
click it (tap it on the phone) to interrupt the agent so it takes that message right away. For Claude
Code and Grok Build, Back to composer (the arrow left of the play button, also in the message's ⋯
menu and in the menu you get by holding the message on the phone) takes it out of the agent's queue
and adds its text and pictures to your chat draft instead, unsent. Pressing Up in an empty chat box
brings back the messages you sent earlier in this chat, newest first (Down goes forward again); it
never takes a queued message back. To queue follow-ups by default, choose Settings > Experience >
Advanced, then turn on **Queue while working** under Settings > Chat > Power User Flags
(`chatQueueWhileWorking`, off by default). On the phone, choose Advanced in Experience and open
Settings > Advanced > Chat. The choice syncs and stays in effect if you change Experience.
While the agent works, the Send arrow becomes a clock. Click it or use your usual send shortcut
to queue a message for the next turn. For immediate delivery choose **Send now** by right-clicking
the clock or holding it on the phone. Idle sends, form answers and side chats keep their usual behavior.
Queued prompts stay in the list above the input. Tab in the chat box queues what you typed (holding Send and Queue in Send's popup do too);
Settings > Chat Box > Tab to queue off (`chatTabQueues`, a Power User Flag) stops Tab from queueing, and the
placeholder and Send's popup stop naming Tab. Settings > Chat Box > Auto List (`chatAutoList`, a Power User Flag, off by default) continues lists: Shift+Enter on a numbered or bulleted line starts the next item, and on an empty item ends the list; the phone's return key does the same. This also applies when reopening the chat
or continuing on another device. A message that has waited about a minute says why under it, for
example that the agent is still working, is waiting for your answer, or that its input box can't
be read yet; in that last case Ghostex keeps trying on its own and, if it still can't deliver after
a few minutes, marks the message Not sent with Retry. When the agent is idle and its input box still
hasn't come back after about four minutes, Ghostex reloads the agent on its own conversation, as
Full Reload does, and the message goes in once the new input box is ready. It does not reload an
agent that is in the middle of a turn, is waiting for an answer, shows background tasks, or was
already restarted automatically in the last ten minutes.
If the agent itself has exited, your next message starts it again on the same conversation. When it
exits again within ten minutes, the chat says so and shows Restart; messages you send wait and go
out after the restart (or on their own once the ten minutes are over).
When a chat message cannot be sent, it stays in the thread with a small card right
under it saying Not sent and why, with the main actions as buttons and the rest in
its ⋯ menu. Retry sends it again, Fix it restarts the agent on its conversation and
then sends it, Start fresh starts the agent over when it has no conversation to
resume, Terminal view shows what the agent is showing, Edit puts the words back in
the chat box and Remove drops the message. If a message you retried fails again,
the card says Still not sent and offers Fix it first. A message still waiting says
why on the same card. Every notice in the chat has the same calm look: only its
icon is coloured, red when something failed and amber when it waits for you. The session gets a
red dot in the sidebar and a Not sent row in Notifications until you deal with
it. A mode the session cannot use is greyed out in the Mode menu, with how to
turn it on.
While the agent works, a one-line card just above the chat box says what it is
doing: the running tool's description (or its command) while a tool runs, and a
working word such as "Considering…" between tools. The conversation ends above the
card, so nothing in the chat ever scrolls under it; at the bottom of the chat it
reads as the last thing in it. When the turn ends the card reads "Worked for 2m 13s"
for a minute and then goes, and that turn's fold reads "Previous turn" beside its
counts, so the time appears once. On the computer, a coordinator's chat with its
list above the chat box has no card: the same line sits at the left of the list's
header. The agent's subagents, its task list,
a coordinator's threads and the commands still running in the background are
small pills on that card (Workers, Tasks, Subagents, Background), each with a
count, also while the agent is idle; the Scroll to bottom and "?" buttons and an
armed Delayed Send sit to their left. A long label is cut with "…" so the pills
keep their full size; hover it to read all of it (on the phone, press and hold the
card). The card itself does not open: click or tap a pill to open its list in a
menu (a sheet on the phone) that opens upward from the chat box's top edge, lined
up with the pill you clicked: its right edge on the pill's, or its left edge for a
pill in the left half of the box, shifted to stay inside the box. On the computer, in a chat that has the Session
details panel, Tasks opens that panel instead (it lists the tasks), and the Tasks
pill hides while the panel shows. The Background list has each running command with its
own timer; hover a row, or press and hold it on the phone, to see the command
itself.
Claude children stay in the Subagents list while the terminal lists them, including
between monitor events. Idle children are labelled Idle and their clocks pause;
click a child's name or task to open its transcript.
The Subagents pill shows for Claude, Codex, OpenCode, Grok, Hermes
and OMP; the sub-agent's name on the tool row that started
it opens the same transcript. Pi has no Subagents pill.
Antigravity's helpers (a sub-agent it starts, or a named swarm of several) show
as a card in the chat instead, where Antigravity started them: the swarm's name
or the helper's role, how many helpers are running and done, and one row per
helper with what it was asked to do and how long it has run. The card stays
after the turn ends. Click a row to open that helper's transcript; helpers can't
take messages, so write in the main chat.
For Codex and Claude, the Subagents list and popup title show the child's latest
model and effort in compact form, such as Opus 5 High or Astra xHigh. Codex rows
show the child's name/path beside the model and effort, after a ‣ separator.
For Claude, hover to see the agent type, such as Explore or general-purpose.
Unrecorded model values are labelled Model not recorded.
When Claude runs a workflow (Claude Code's Workflow tool, a script that starts
several agents in phases), the chat shows it as one Workflow card instead of a
plain tool row: the workflow's name and description, how many agents are working
and done, each phase with its progress (such as Map 2/2), and one row per agent
with a short preview of what it is doing or what it answered and how long it took.
The card keeps updating while the workflow runs. Click or tap an agent to read
its whole transcript, and use Show full script under the card to see the script
Claude ran. The card stays in the chat after the workflow finishes, even when the
turn that started it is folded.
A slash command shows as your own message, with the command in monospace, whether
you sent it from chat or typed it in the terminal, and it stays in the conversation
after a reload. What the command printed shows as a short note under it; click or
tap a note with more than one line to see the whole output. Model, effort, Fast
mode, and compaction results keep their status rows.
During `/compact`, Claude, Codex, and Grok Build show a compaction card above the input.
Hermes's `/compress` uses the same flow. Claude shows its reported progress;
Codex, Grok Build, and Hermes show a looping bar. A Hermes `/compress` sent from chat that
finds nothing to compact shows Nothing to compress. Messages sent or queued during compaction
wait until it finishes without a delivery warning.
To compact before sending a new prompt, press `⌥Enter` on macOS or `Alt+Enter` on Windows and Linux in the chat box,
Option-click Send (Alt-click on Windows and Linux), or right-click Send and choose Compact & Send. Ghostex sends `/compact` first,
then puts your written prompt in the queue above the input to send after compaction.
On a Codex chat whose last turn is more than 30 minutes old (its prompt cache is gone by then), the chat box
shows an "Option + Enter to compact then send" hint ("Alt + Enter" on Windows and Linux) until the next turn.
Compact context in Session details (the context ring) sends `/compact` the same way a typed
`/compact` goes, and says why in the chat box when it can't run.
When you send to a big chat after a long break, a card above the chat box asks **Compact before
sending?** and says how full the chat is and why it asks: after a break (an hour for Claude, 30
minutes for the others) the agent reads the whole chat again. Pick Compact, then send or Send
now; without a pick it runs your last one after 5 seconds, and sends without compacting if you
never picked. Moving the pointer over the card pauses the countdown, and typing or pressing the
card stops it. Settings > Agents > Defaults > Offer to compact before sending sets when it asks.
Automatic, the default, goes by the size the agent compacts at by itself. For Claude it is that
size: 367K tokens in a 1M chat, which is Claude Code's own number (its 400K automatic size minus
the 33K it keeps free), and 167K in a 200K one, so the card seldom shows there. It doesn't know a
size you set with Claude's `/autocompact`; pick a size here then. For the
others it is 80% of it: 196K for Codex with 272K, 174K for Grok Build with 256K, never under
100K or over 500K. Or pick 200K to 500K, or Never. The i beside the setting explains the choices
and lists each agent's size. On the card,
Don't ask again: This chat stops it in that chat for good, and Always sets Never. Your last pick is
kept for every project and chat on that computer (`compactBeforeSendingChoice`). On the phone
the row is under Settings > Chat > Every agent. Settings: `compactBeforeSendingAbove`,
`offerCompactBeforeSending`.
Quick Compact (Settings > Extensions, on Staff picks and the Beta tab, on by default) makes
compacting take seconds in Native Claude and Codex chats, also in the middle of a long job. For
Claude, once the chat is about two thirds of the way to the point where Claude compacts by itself,
Ghostex has Claude write the summary on a copy of the chat while the work goes on. When the chat
fills up (or you send `/compact`), Claude moves onto that summary between two steps, with
everything since the copy kept word for word, and goes on with the job; background commands,
subagents and queued messages are not touched. If the chat fills up before the summary is ready, or
anything changed in between (another model or effort, a rewind, the session slept) it compacts the
usual way. This needs Claude Code 2.1.357 or newer; with an older one the chat moves between
replies only, with a short restart of Claude, and a long job compacts the usual way. Each background summary counts
toward your plan's usage, even one that is never needed; setting
`"precomputeCompactionEnabled": false` in your own Claude settings turns it off. Codex chats use
Codex's own version, which Codex still marks as in development: Codex writes the summary once the
chat fills 85% of its window and moves onto it at its next step, also in the middle of a job. A
Codex older than 0.163, or one where you set your own compaction size
(`model_auto_compact_token_limit`), keeps compacting the usual way unless you turn the Quick
Compact switch off and on again yourself. Terminal-based Claude chats already get
Claude Code's own background summary. Setting: `backgroundCompactionEnabled`.
Approval and dialog cards (Claude Code, Codex and the other agents) list the
agent's choices as numbered rows: press a row's number or click it. Cmd+Enter
(Ctrl+Enter on Windows and Linux) picks the row highlighted in the terminal and
Esc picks No, or closes a dialog that has no No row. Show terminal output opens
what the agent printed above its question. In narrow chats, notice cards hide
Show terminal output; Open terminal remains available.
If a pick on a dialog card doesn't go through (the card says the agent's dialog
changed), the card gets a **Dismiss** button: close it and answer the agent in
the terminal with Open terminal. Messages you send while that dialog is still
open on the agent's screen wait until it's answered.
When an agent asks whether to trust the folder it runs in (Claude Code, Codex,
Copilot, Grok Build, Antigravity, Pi and Factory Droid have such a
question; OMP, OpenCode and Hermes don't), chat shows it as a **Trust this
folder?** card naming the agent and the folder, with two buttons: **Trust
folder** (Cmd+Enter, Ctrl+Enter on Windows and Linux) answers yes for you, and
**Don't trust** (Esc) answers no. The agent then remembers your answer for that
folder the way it does when you answer in its own prompt, which Terminal view
still shows as it is. Older Claude Code builds' "Do you trust the files in this
folder?" screen has no safe automatic answer, so that card asks you to answer in
the terminal.
**Trust project and worktree folders** in Settings > Permissions > Everyday
auto-approvals (`trustProjectFoldersAutomatically`) is on with the Ask for risky
things and Skip permissions levels and off with Ask for everything. Turned on, Ghostex marks
each project and worktree folder trusted the way the agent would if you answered
yes before it starts an agent there, and answers the question for you when a
session runs in a project you added, a folder inside it or a worktree Ghostex
made for it, so sessions never stop at it. Only the folder the session runs in
is trusted, never your home folder or a folder above it, and the agent's own
approvals of commands and edits still ask you. Only the setup flow or Settings
on that computer turn it on; the phone, another computer, the `ghostex` CLI and
agents can turn it off but not on.
Folders remembered earlier with Trust and Remember are still answered for you,
whichever agent asks; they are kept per computer in `workspace-trust.json`
inside Ghostex's gxserver state folder, and deleting a folder's entry there
makes the agent ask again.
If Codex says **Conversation open elsewhere**, choose **Continue here** or press
Cmd+Enter (Ctrl+Enter on Windows and Linux) to close the other matching Ghostex
sessions and retry here. This stops their running work but keeps conversation history.
If the conversation is open outside Ghostex, close it in that app and choose
**Retry** with the same shortcut. Your draft stays editable and is not sent by recovery.
While Claude Code writes a reply, the chat shows the text as it appears in the
terminal, updated about once a second, and swaps in the saved message the moment
Claude records it; nothing to enable.
The live tool card at the bottom of chat shows current work until the same tool
is available in the conversation. It clears when the turn ends, you stop the
agent, or the agent asks for input. Completed searches and commands stay in
that turn's expandable work details; changing model or effort does not bring
them back. Background commands that are still running, compaction, and
requests for approval keep their own status cards. For Claude Code, the
background card lists each command still running on its own row, named the way
the agent described it, with how long it has been running; hover a row (press
and hold on the phone) to see the command itself. When one finishes, a row in
the chat says so, with its exit code only when it did not succeed.
In an OMP chat, a finished background job is such a row too (click it to read the result),
a message from another OMP agent is a "Message from" card, and the advisor's notes are one
"Advisor shared notes" card whose severity pills (such as "1 concern") show what it holds; click it
to read the notes. On the phone the card shows the most serious note's severity and how many
other notes there are.
Chat follows the app theme by default. In Settings > Themes > Chat colours, set Chat theme to Light, Dark, or System for a separate appearance, or choose Follow app to use the main Appearance (`sessionChatTheme`, `sidebarTheme`).

The chat's size follows Scale in Settings > Size & Zoom (see Appearance and app): Scale sizes the chat together with the sidebar, Files and the terminal text, and with Scale areas separately on, Chat zoom (%) sizes it alone, including messages, controls, and the prompt composer, from 70% to 200% in 5% steps (`sessionChatZoomPercent`). With a chat focused, Cmd+= and Cmd+- (Ctrl on Windows and Linux) step whichever of the two applies, so every chat changes size together and the new level is saved; Cmd+0 sets it back to 100%.

To search a chat, press Cmd+F (Ctrl+F on Windows and Linux) with the chat focused, including while typing in the chat box. Only what you can see is searched: text inside a folded turn, tool group, thinking or collapsed card, or the hidden part of a long message behind Show more, is skipped until you open it. Every matching word is highlighted, the current one more strongly, and the counter shows which match you are on. The search starts at the newest match, the one nearest the bottom of the chat, and counts from there (1/42 is the newest; a + after the total means older messages aren't loaded yet): Shift+Enter or the up arrow goes to the previous, older match (loading older messages when it needs them), Enter or the down arrow back toward the newest, and the chat scrolls to it. Escape or the close button ends the search and returns you to the chat box. On the phone, Search Conversation in the session's menu opens the same search.

Toggle chat and terminal for a session with one click on the pane header or
the pane hotkey. Compatible agents can default to chat. On macOS and Linux,
Ghostex can release unused terminal viewers for persistent sessions and load them
again when needed. The agent keeps running while you use Chat or another project;
returning to Terminal reconnects to the same running session. This does not sleep
the agent.
When an assistant message
has tool calls, click its text or the chevron beside it to expand the tools directly
under that message. Its full text and formatting stay visible when collapsed;
links and code controls keep their own actions. A chat in Detailed view
(More actions > View) opens these tools by default, along with
each finished turn's "Worked for" log; close
one with a click and it stays closed. A tool call the agent described (for
example "Search for config files") is named by that description in every mode,
in the reply's own font and a slightly dimmer colour, instead of the tool's name
and its command; click the row to see the full command and its result. An opened
web search lists its results instead of the raw output: one row per result with its
title and site; click a row to see the result's description, when the search gave
one, and its link, which opens the page. An opened file search ("Searched for",
"Found files") lists the files it found, with how many lines matched when the
search counted them; click a file to open it at its first match, or right-click it
(hold it on the phone) for its file menu. A long list shows its first 20 and a Show
all button. File writes and code
edits appear outside the tool groups while the agent works. As soon as the agent
finishes a turn, its tool work folds away under "Worked for Xs" above the final
reply (open by default in Detailed view); click that
line to open or close it. When a turn shows
"Worked for", all its file changes are grouped in a collapsed "N files changed"
section directly below it. Older history loads with completed turns already
collapsed, so you can scroll through prompts and answers without passing through
their tool logs first. Expanding older work or its files loads those details on
demand; the original history remains available. The count includes each file once, even if it was
edited repeatedly. File changes show as one card per message (or per turn in
that section): its header says how many files changed, the folder they share,
and the total added and removed lines with a green/red ratio bar, and on the
desktop Review all opens the project's Changes view to review them. Each
file is a row with its name, its folder, an Edited, New or Deleted tag, its
green/red counts and a five-block change bar. Click a row to open its diff,
with the file's own line numbers and the function each change sits in (for
Claude sessions); under the first seven lines, Show all N changed lines shows
the rest and Open file opens it in Editor or Files, just like a file reference
pill; Copy path and Open file location sit beside it. Enable Show file edit previews in Settings > Chat Transcript to open every row to its
first seven lines by default. Local folder links in desktop chat open your system file explorer; remote
folder links open in this computer's VS Code view so you can browse the remote files.
A link to an app shows it in the file explorer instead of starting it, and a link
to a program, script or installer asks before opening it (Show in Finder is the
default; Open Anyway opens it).
File reference pills in the composer also open with one click using the same
VS Code/Files preferences as transcript links. Double-click a composer pill to edit
its reference text. Every file the chat shows has Copy Path and the location row:
right-click a file reference, a file edit row, a tool row that names a file, a
picture or an attachment for Open in VS Code, Open in Files (every file except
folders and media), Copy Path, or the location row, and each file in Files & Links has
copy and location buttons. Files a browser shows well (HTML, SVG, PDF, Markdown,
pictures, video, audio, plain text, logs, CSV, JSON and XML) also get Open in
Embedded Browser and Open in External Browser at the top of that menu, as a web
link's menu has, for a chat on this computer or another one; Ghostex web shows
Open in External Browser only, which opens a new tab. The location row is left out
for a remote session's files (they are on the other computer) and in Ghostex web;
on the phone, hold the file for Copy Path, and for Open in Browser, which shows
it in the Web preview (when the computer runs a Ghostex that has it).
In chat the location row names what the path is (Open File Location, Open Folder
Location, Open Image Location, Open Video Location); elsewhere it reads Open File/Folder
Location. It appears directly below the path-copy actions
in chat, Git changed files, and Files menus, and opens
the location in the machine’s file manager. It requires a local desktop path.
Videos, audio files, and PDFs added to a chat are labelled Video #1, Audio #1, or PDF #1,
and clicking one (or choosing Open Video from its menu) opens it in the system's default
app on macOS, Windows, and Linux instead of the code editor.
Right-click the picture in an opened chat image preview for Copy Image, Copy Path, Save Image,
Reset Zoom (while zoomed in) and Dismiss; right-click around it to close the preview. Click the picture itself to step
through three zoom levels, the last one showing it pixel for pixel, and once more to return
it to the fitted size; the cursor shows whether the next click still zooms. Each step keeps the
spot you clicked under the pointer, and dragging a zoomed picture moves it around.
Disabled Code and Files views are omitted from the menu.
Hosts without an editor copy the path on click.
Click the card background, circle, or change counts to expand or collapse the full diff.
Only clicks directly on the path or filename open the file. The
circle's center turns white on hover. An open code preview and its left rail
also toggle the diff. After expanding or collapsing, the header stays visible;
chat scrolls to it if needed. This covers Claude's Write and Edit tools and Codex's apply_patch
changes.

More actions > View picks one view for the chat: Summary, Normal or Detailed.
Picking one turns the others off, and the View row names the one in use.

Normal is the view new chats start in. Tool groups
without a message above them collapse to a tool-call count, tool rows hide
command previews, and the work under each reply stays folded until you open it;
expand a tool to inspect its full input and result. File edits
collapse under "Edited 1 file" or "Edited X files", counting each path once; expand
the row to see the usual file and diff cards. With Quiet View on (the default),
Normal folds the work between two replies into quiet lines. Detailed is Quiet View
with every line open, so the tool calls and file edits between replies all show and
switching between Normal and Detailed only opens or shuts lines; you can still shut a
line by clicking it. Summary is described below. The view is kept
per chat, so a chat you set to Detailed stays Detailed, and it follows you: the
computer that runs the session keeps the view you picked last on any device (the
View level and the Quiet View choice), so the phone, the desktop and Ghostex in a
browser open that chat the same way. A device takes it when it opens the chat, and
a chat already open elsewhere follows within a few seconds; one that could not reach the
computer keeps its own pick and hands it over later, and the newest pick wins. A
computer on an older Ghostex keeps no view, so each device keeps its own. Turning Summary off, by
any route, always goes back to Normal. To have new chats start in Detailed, set
Settings > Chat Transcript > New chats open in to Detailed view (`sessionChatDetailedView`).

While a chat is in Summary or Detailed view, a "Summary view" or "Detailed view"
chip sits at the left of the strip along the top of the chat box; hover it and
click its X (or click the chip) to go back to Normal. A chip alone is enough to
show the strip. The phone app has the same View choice in its chat box's More
actions, the same chip (its X always shows; tap the chip), and the same New
chats open in choice in its Settings > Advanced.

While the agent is working, its thinking shows as a closed "Thinking…" card with the newest finished line beside it, so it never pushes the rest of the chat away; click (or tap) the card to read the whole thought, which keeps the newest lines in view as they arrive, and click again to close it. The commands the thought runs stay in view below the card, and when the turn ends everything folds into its "Previous turn" card as before. This works the same for every agent, on the computer, the web and the phone.

Show thinking in grey (Settings > Text & Fonts > Power User Flags, on by default) shows the agent's thinking in grey, so it reads apart from the agent's replies, which Text strength sets how bright (`sessionChatMutedThinking`); the phone has its own switch, Grey thinking, in its Settings > Chat, off by default.

Tool call lines (Settings > Extensions > Staff picks or Beta, off by default; on the phone, Settings > Chat > Tool call lines) draw each run of an agent's tool calls as one quiet line with no box: its tools' icons, the running call's own words while it runs (with "+2 more" for the run's other calls), then the call's words for a run of one or "Used 3 tools" for a longer run, with a red "1 failed" count and the time. Click (or tap) the line to see its calls as rows, each in its tense with its result and time and the reason for a failure; Detailed view opens every line and Normal keeps them shut, and a call waiting for your approval opens its line. Opening a call shows its output's first 12 lines and a Show all button for the rest. A run that starts a background task, or reports one ending, stays as rows (`chatToolCallLines`).

A call that is still running shows a light sweeping across its words in every look: the tool rows and Tool call lines.

**Steps only you can do (Needs you to-dos).** When an agent hits a step only you can do (a sudo command, a tap on your phone, a sign-in, a check by eye), it puts it in the list above the chat box as a to-do, on its own, without being asked. The to-do says what to do; a command to run shows under it as a chip, and clicking (or tapping) the chip copies it (Copy command is also in the row's ⋯ menu, or its long-press menu on the phone). Press Done when you've done it, pick one of its answers if the agent offered some (such as Works or Something's off; an answer with a small "i" on it has a short explanation you read by hovering the "i", or tapping it on the phone), or press Reply to say something else; the agent gets "Q61: Done" (or your words) as a message, after its current turn if it is working. Dismiss in the row's menu takes it away. A to-do stays until you answer it or the agent sees it done itself, even if you clear the chat, and it turns the session's sidebar dot pink and alerts you like an open question does (Settings > Notifications decides). In a coordinator's worker, the to-do goes to the coordinator's Needs you list instead, and your answer still reaches the worker. Agents use `ghostex needs-you add "<what to do>" [--command "…"] [--answer "<label>" --answer-detail "<label>=<explanation>"]`, `ghostex needs-you list`, `ghostex needs-you done Q<n>` and `ghostex needs-you drop Q<n>`.

To-do and status details link bare file paths the way chat does. To link a local path containing spaces, use `[Report](</absolute/path with spaces/report.html>)` in `--detail`.

**What you answered (Recent).** Under the list above the chat box, the Recent drawer keeps everything you answered in the last 24 hours: questions, to-dos, Live pages, forms and approvals, each with the icon it had while it waited, in green (a denied approval stays red). It shows the newest five; See all answers opens the whole day with a search. Click one to see it again, read only: a question or to-do shows its details, its choices with your pick marked and what you typed, a Live page opens with your picks and notes, and a form opens with your answers. Nothing there can be changed or sent again; Show in chat takes you to where it was asked. The phone has the same drawer.

Chat look (Settings > Chat Transcript, beside a preview of the chat) has four opt-in settings for a quieter, Slack or Claude Code style chat. With all four at Default the chat looks as it always has. Message layout set to Left aligned starts every message at the same left edge instead of putting yours on the right. Your messages set to Band puts yours on a soft full-width strip and also left-aligns them. Chat box matches transcript width (Settings > Chat Box, shown while Transcript width is a percentage) makes the chat box as wide as the transcript when Transcript width is set to a percentage (computer only). Message spacing set to Compact puts messages closer together and keeps a small row under each message for its time and ⋯ menu; on the phone that row shows the time. Agent replies in a bubble (Settings > Chat Transcript, off by default) draws each agent reply in a grey bubble, like your own messages, so several replies stand apart from the work around them and from each other. Show who sent each message (Settings > Chat Transcript, off by default) puts the agent's logo, name and model ("Claude · Opus 5.5") above each final reply and a quiet "You" above your own messages; the work in between stays unmarked, and it works with or without reply bubbles. On a tablet (an iPad, or an Android tablet) the phone's transcript uses the full width by default; with Custom Transcript Width on (Settings > Advanced on the phone), its percentage applies instead, and phones keep the standard column. The phone follows the computer's choices for all but the chat box width, and picks up a changed look the next time a chat opens or catches up after a lost connection (`chatMessageLayout`, `chatUserMessageStyle`, `chatComposerMatchesTranscriptWidth`, `chatMessageSpacing`, `chatAgentReplyBubble`, `chatShowMessageSender`).

Quiet View makes a chat read as the conversation: your messages, the agent's replies, Live pages and forms, questions and your answers, approvals waiting on you, errors and messages that were not sent stay in view, and everything between two of them (reports from threads, messages sent to them, tool calls, the line that says which work items changed, turns that ended without a reply) folds into one quiet line that counts it, for example "3 reports · 1 message sent · 3 tool calls · 1 item updated". Click the line to see all of it in order, as the full chat shows it; an open line drops its counts and says only "Working", how long the agent worked, or "Reports", since what it holds is in view. Inside, a single turn's card says what it did ("4 tool calls") instead of repeating the time, and when the line holds several turns their tool calls sit right under it, with a small "Then · 22s" mark where the agent picked up again. A line with nothing inside, such as a quick reply that took no tool calls, has no arrow and does not open. Click it again to shut it. While the agent works the line counts up instead of the cards piling up. Every chat opens in Quiet View; More actions > View > Quiet View turns it on or off for any chat, and the chat remembers that choice. When a chat's view differs from its default, a small Quiet view or Full view chip at the left of the chat box's pill row switches it back in one click. Summary view, which folds more, wins while it is on, and Detailed view is Quiet View with every line open. Agent work Reduced and Quiet and the Tool call cards preview are gone: Quiet View replaced them, and a chat that used one of them opens in Quiet View. Settings > Coordinators has Coordinators open in Quiet View (on), and Settings > Chat Transcript has Other chats open in Quiet View (on; turn it off to have other chats open in the full Normal view), and Expand the last turn in Quiet View (on), which shows the work after the newest reply, or the running turn, open until a newer reply comes. Quiet View is on the computer, in Ghostex in a browser and on the phone, which follows the computer's three settings and has the same Quiet View row in its chat box's More actions > View; with a computer on an older Ghostex the phone shows the full chat (`chatQuietViewCoordinators`, `chatQuietViewChats`, `chatQuietViewExpandLast`).

Marked handovers: your coordinators and their threads begin each part of the reply
they hand back with a marker (a coordinator's work items show above the chat box and in the Work panel either way, see Coordinators). What happened comes first: ✅ Done, 🚀 Shipped,
📣 Comms (replies sent outside, such as GitHub or Discord), 🛫 Kicked off (work started this turn), 🔄 In progress (running now),
📦 Held for release and 🧪 Untested. What needs your attention comes last, so it is the
last thing you read: ⚠️ Read this, 🛑 Blocked, 💡 Suggestions and, at the very end, ❓ Needs you. A section shows only
when it has something, and every bullet under a marker starts with a capital letter; a thread's report to its coordinator is marked too.
Settings > Chat > Marked handovers picks who does it: Coordinators only (the default), Every session
(every other agent session Ghostex starts too) or Off (coordinators answer with a few sentences of
news). A coordinator writes each reply as these sections with bullets under them, and anything under
its Needs you or Blocked is also a question or to-do waiting above the chat box, named by its tag,
so you always have something to answer. A thread marks its report to its
coordinator under all three. An agent the setting does not cover writes as usual. Every session
reaches Claude Code, Codex and ZCode; coordinators get it through their guide. This used to be
a switch, Marked handovers in every session, plus the advanced Coordinators answer without markers:
the switch on is now Every session, off is Coordinators only, and coordinators that answered without
markers are now Off. A change applies
to sessions started or resumed afterwards, and to a coordinator from the next message it gets; a running agent keeps the
instructions it started with until it is resumed. The chat colours each marked section by
its kind, in the style picked under Marked sections style right below the
setting (shown unless it is Off): coloured labels (the default), a thin left rule, or a coloured
badge naming the kind; the eye button next to it previews all three side by
side. Show marker emojis, under it and off by default (an advanced setting, not recommended), adds the marker emoji
to every style; while it is off the colour and the label show the kind.
Copying a message still gives the agent's own text. The phone app sets both in
its own Settings > Chat > Marked sections, which also offers Plain text.
Heading colour strength (Settings > Chat > Marked handovers, under the style, an advanced setting, 0% to 100%, default 30%) sets how strongly the coloured headings stand out: lower values fade them toward the normal text colour, and 0% leaves plain bold text; the phone follows the computer's value.
Settings: `markedHandovers` (`off`, `coordinators`, `all`), `markedHandoversStyle` (`labels`, `rule`,
`badge`), `markedHandoversEmoji`, `markedHandoversHeadingStrength`.

Tell agents about Ghostex (Settings > Agents > Power User Flags, on by default) gives every agent
session Ghostex starts a short note that it runs in Ghostex: Ghostex can show
Live pages, Ghostex forms and Ghostex visuals in the chat, open pages the agent
builds in its own browser, run other agents and coordinators, and explain or
change its own settings. The agent uses it only when you ask for one of those
things, and then reads the details from `ghostex agent-guide`. Reports and
findings come in the chat, however long, unless you ask for a Live page (say
"live page" in your message, or put it in your own instructions to get one every
time); a coordinator still uses your Inbox and Live pages for its reports. The
note also asks every agent to link the files, PRs and issues it mentions so you can
click them, and to keep the images it shows you in Ghostex's image folder, so
they still open after a restart. It reaches
Claude Code, Codex, ZCode, Antigravity, Grok Build, Copilot, Kiro,
CodeBuddy, Qoder, Pi, OMP and Factory Droid when they start; in other agents
(OpenCode, Kimi Code and the rest) type `/ghostex` (`$ghostex` in
Codex) to send the agent to `ghostex agent-guide`. That Ghostex skill installs
from Settings > Integrations > Agent skills or with `ghostex agent-guide
install-skill`. A change applies to sessions started or resumed
afterwards. Agents can also ask Ghostex Help themselves with `ghostex help ask
"<question>"`, which starts (or reuses) a Ghostex Help chat in the Ghostex
project and prints its answer. Asking again while that chat is still answering
waits for its answer instead of starting another chat, and a Ghostex Help chat
never asks Ghostex Help itself. Setting: `agentGhostexNote`; CLI: `ghostex
agent-guide`, `ghostex help ask "<question>" [--new]`.

Catch Me Up: a built-in extension, off by default; turn it on in Settings >
Extensions (Built-in tab, or Staff picks) and the chat box shows a Catch Me Up button at its top right while it is empty, on
the computer and on the phone; it fades out as you start typing and back in
when the box is empty again. Clicking it has your Background model
(Settings > Background model, a small, cheap model such as Claude Haiku or Codex's mini
model) read the session's last 30 agent messages (and your messages between
them) and opens a card above the chat box that says what
the session is working on, then what needs you, what is blocked, in progress,
done, untested, kicked off or shipped, coloured like marked handovers. It takes
a few seconds; Refresh writes a fresh one, Copy copies it, and Close or the
button again closes it. Nothing is sent to the session's own agent. If the
Background model's agent is not installed, the card says so; pick another one
in Settings > Background model. While the Background model is Off, the card says so. Setting: `chatCatchMeUp`.

Session details panel: always on, for every agent chat. The Session Details
button at the top right of the window, next to the ⋯ menu, is a small context
ring with its percentage; point at it to see the context's tokens ("250k / 1m"),
and click it to show or hide the panel of the chat you are in (one switch for
the whole app, remembered across restarts). To take the button off the header,
right-click it and pick Unpin from header: it moves into the header's ⋯ menu,
which still opens the panel, and the pin on its row puts it
back. It opens in the same spot as the
Work panel, at the same width: when the chat is wide enough the panel sits on
its right as its own column and the conversation moves over to make room; when
it is too narrow the panel opens as a floating card under the ring, and a click
on the chat closes it. Opening Session details while the Work panel is open
swaps one for the other in place. On the phone the same ring sits in the chat's
header and opens the cards as a sheet (Changes opens the phone's Changes view).
The panel has two parts, Overview and then Limits, two areas one under the
other, both open at first, on the computer and the phone alike; click or tap an
area's title to fold or unfold it, and Ghostex remembers each one for the whole
app, so the panel opens the way you left it in any chat. On the computer
the chat box has no context ring (the header's button is where the context use
shows); on the phone the chat box's ring opens the panel at the Context card. A
chat without the panel has Context window in More actions > More.

Overview holds Environment (the computer, by its icon and name, or the
box the session runs in, its folder and account, the agent's version, and how much memory
the session's processes use while it runs on this computer); Changes (the branch, then lines
changed on it against main, uncommitted edits included, with Commit, Create PR or View
PR); Context (how full the context window is, with Claude's own breakdown into
messages, memory files, skills, tools and free space; it starts folded, still
showing how full the window is, its bar and Compact context, and clicking its
title shows the breakdown, a choice Ghostex remembers; Ghostex asks a silent read-only copy
of the session, so nothing is typed into it and no tokens are spent, and it
counts again after a turn ends at most every ten minutes, or when you press the
refresh button); Tasks (Claude's task list; clicking the chat's Tasks pill opens
the panel, and the pill hides while the panel shows); Connectors (your workspace's
connected apps and every MCP server the session loaded, green when ready, amber
while connecting or needing a sign-in; Manage opens Settings > Connectors);
Skills (the ones the session used, then all of them; click one to open it in
Agents Hub); Memory files (the CLAUDE.md and AGENTS.md files Claude loaded;
click to open); Background tasks (its title row says how many are running and has
a Stop all button; then each running command with its latest activity line, time
and a stop button, then the finished ones; clicking the chat's Background pill
opens the panel scrolled to this card and flashes its outline or, without the
panel or on the phone, opens the Background menu with each task's latest activity
line and a Stop background work row for agents that support stopping background
tasks, and the pill hides while the panel shows; Stop all, like Stop background
work, ends every running command and says so when one is still running, and a
watch Claude set up, the
rows that read Watching, has no stop button: ask Claude to stop it); and Agent
(the agent's other settings). Limits holds Plan limits (each limit with when it
resets), Cost and time and Cache, each showing every row the agent reports, and
a Customize session details button, which picks what the Chat Status Line pins. A card's title folds
it, except Context. Claude task list (Settings > Agents > Power User Flags, on by
default) starts Claude with its task list tools, which
recent Claude models only get when Ghostex asks; it applies to Claude sessions
started or woken afterwards. Claude only for now. Settings:
`sessionDetailsClaudeTaskTools`, `workareaHeaderPins` (the header's pins). Command:
`ghostex read-session-details <selector> [--refresh] --json`.

Agent memory: Claude Code saves notes about you and your projects and reads them back at the
start of every new chat (on unless something turns it off), and Codex has the same as its
memories feature (off by default). Expand Claude Code's or Codex's row in Settings > Agents: its
Memory group has Claude memory or Codex memories, a switch for the computer picked at the top of
the page (this computer or a connected remote one). The switch shows what that computer's files
say and changes nothing until you flip it; flipped, Ghostex writes `"autoMemoryEnabled"` into the
settings.json of every Claude account there (your Claude folder, each Claude Swap account and each
profile, writing through a linked file) or `[features] memories` into every Codex config there,
touching no other line, so it applies to the agent run outside Ghostex too. While memory is on for
any account there, or a project in Ghostex turns it back on with its own `.claude/settings.json`,
`.claude/settings.local.json` or `.codex/config.toml`, the agent's row says Memory is on with a
yellow triangle and the Memory group names the accounts and projects. The notice says why
Ghostex suggests turning memory off (old or wrong notes can steer agents off course and make runs
hard to repeat) and that it also applies to the agent outside Ghostex; its Turn off button flips the
switch off. A Claude settings file whose `env` sets `CLAUDE_CODE_DISABLE_AUTO_MEMORY` wins over the
switch; the notice says so and shows no Turn off. Dismiss folds the notice into a yellow i beside
the switch and hides the agent row's triangle on that computer, even if memory stays on; click the i
to see the notice again.

Settings warnings: a warning or error about one setting shows as a card inside that setting's row,
right under it, on the computer and the phone. A warning (something to fix, such as Memory is on or
a missing API key) has Dismiss, which folds the card into a yellow i beside the setting's control;
click (or tap) the i to see the card again. An error (a change that didn't save, a value that isn't
valid) has no Dismiss and goes away when the next try works.

Idle compaction and compact before sending: Claude Code compacts a long chat that has
sat idle for about 54 minutes, just before its 1-hour prompt cache expires, so your next message
doesn't re-read the whole chat uncached. Claude Code does this itself only in a Terminal-based chat;
in a Native Claude chat Ghostex sends the `/compact` for it, about 52 minutes after the last turn
ended, under the same switch and size, quietly (no finished notice). Agent Auto Sleep (and Ghostex's own idle stop of a Native chat)
waits for a qualifying Claude chat's idle compaction to finish (or until its 1-hour cache ends) before sleeping it, while smaller chats,
already-compacted chats and other agents sleep on the normal schedule. A busy coordinator whose context
reaches Compact chats above also compacts when it is idle between reports (while Compact idle chats
automatically is on, for any agent with a compact command): Ghostex queues thread
reports and notes that arrive while it compacts (urgent reports that need you or are blocked still go
through right away) and delivers them in arrival order once compaction finishes and the
coordinator is idle. Expand Claude Code's row in
Settings > Agents: its Context group has Compact idle chats automatically (on by
default), its own Compact chats above (Inherit by default), Compact workers before a coordinator returns to them (on by
default; waits for Claude's 5-minute or 1-hour cache, or 30 minutes for Codex) and Use a 1-hour
prompt cache (off by default). Idle compaction runs only on a 1-hour cache, which a Claude subscription gets; an
API key, Bedrock, Vertex or Foundry gets 5 minutes unless Use a 1-hour prompt cache (in Claude Code's row, shown with the page's Power User Flags) is on, and
1-hour cache writes cost more. Ghostex passes a value to Claude only once you have changed it in
Ghostex (then it wins over your Claude settings files, even when it matches Claude's default); one
you never touched leaves your own Claude settings in charge. They apply to Claude sessions started
or resumed afterwards. On the phone they are in Settings › Chat › Claude Code, for the computer
picked there (a computer needs this Ghostex version or later). The Session details Cache card shows
the cache length, when the chat will be compacted if it stays idle, or that a 5-minute cache never
compacts while idle. Antigravity, OpenCode and Grok Build do not compact an idle chat themselves, so
Ghostex does it for them: a chat of theirs at or above Compact chats above that has sat idle for 25
minutes (counted from the end of its last turn) gets the agent's own compact command, once. It raises no notification and leaves the chat read or
unread as it was. Each of the three has Compact idle chats automatically (on by default) in its row's Context group in
Settings > Agents; a custom agent that works like one of them follows that agent's settings.
Compact chats above, under Defaults on Settings > Agents, is the size at and above which a chat
counts as long for every agent (100K to 500K, 200K by default): idle chats are compacted, and
Ghostex compacts before carrying a session on. The card before sending has a size of its own, Offer
to compact before sending. Claude Code,
Antigravity, OpenCode and Grok Build each also have their own Compact chats above in their row,
shown while their Compact idle chats automatically is on: Inherit (the default, shown with the shared size, as
in Inherit (200K)) follows the shared size, and a size chosen there sets when that agent's idle
chats are compacted. A chat
idle for more than 30 minutes is left as it is, a Terminal-based chat with text typed in its
terminal is not touched, and Auto Sleep and Ghostex's own idle stop of a Native chat wait for a
chat that is about to be compacted. Copilot has no such switch: Ghostex cannot read the size of a
Copilot chat. Settings: `claudeIdleCompaction`, `claudeIdleCompactAbove`,
`offerCompactBeforeSending`, `compactWorkersBeforeReturn`, `claudeOneHourPromptCache`,
`antigravityIdleCompaction`, `opencodeIdleCompaction`, `grokIdleCompaction`,
`claudeCodeIdleCompactAbove`, `antigravityIdleCompactAbove`, `opencodeIdleCompactAbove`,
`grokIdleCompactAbove`.

Why was my chat compacted: when a chat is compacted without you asking, it shows one quiet line that
says what happened, how much smaller the chat got and why: while idle, before a coordinator's
message, before your message (the compact card's countdown ran out), by Quick Compact, when the chat
was full, after a restart or a usage limit. It never shows as a `/compact` you typed; one you typed
or pressed stays yours. The line's three dots turn that kind of compaction off for every chat it
covers, with Undo, and open its setting. Turning it off counts for the open chat at once, except for
a Terminal-based Claude chat, which keeps it until you reopen it; the line says so. An agent that
compacts by itself because it ran out of room can't be stopped from Ghostex. Compactions from before
this version, whose reason was never recorded, say only Chat compacted. On the phone the line and
its menu are the same.

Files & Links: More actions > Files & Links (or its shortcut, Option+Ctrl+L
on macOS and Ctrl+Alt+Shift+L on Windows and Linux, changeable in Settings >
Hotkeys) opens a menu that floats above the chat box, without pushing the
conversation up, listing everything the session mentioned, on the computer and
on the phone (where it opens as a sheet). Click outside it or press Escape to
close it. Attachments
holds every picture (pasted, attached, or shown by the agent) and every file
you attached; Files holds every other file or folder you or the agent mentioned
and every file the agent created, edited or deleted (tagged New, Edited or
Deleted); Links holds every web address, with its link text. Each item is
listed once, newest first, with how often and when it was first and last
mentioned, and a filter box appears once the list is long. Click an item to
open it: a picture in the image preview, a file the way a file link in the chat
opens, a link in the browser. First and Last (or Show) scroll the chat to the
message that mentioned it; on the phone, hold a row to see them. In an
coordinator's chat the list also covers every one of its threads, done ones
included, grouped by thread title, and Open thread opens the thread that
mentioned the item. Agents can read the same list with `ghostex
read-session-files-links <session> --json`.

Summary mode folds each turn down to your prompt and a closed "Agent reply" row;
older ones open with a click and hold every reply the agent gave to that prompt.
Under your newest prompt only the last reply is open, with the earlier replies and
reports behind one closed line above it, such as "2 earlier replies · 1 report".
While the agent works, that turn's Active work shows open the way Quiet View shows
a running turn: the agent's words, pages, questions and approvals stay in view,
and each run of tool calls, thinking and reports is one line that counts it
("Working · 3 tool calls so far"); Expand the last turn in Quiet View opens the
newest of those lines. Work the agent does after a reply in the same turn, when a
thread's report or a background task wakes it, shows there too. Live pages stay
under their prompt as a compact row (title, open-questions count if any, and
Open; click to expand the full preview), Ghostex visuals stay in full, and so
does a Ghostex form or question until you answer it; a strip of the pictures the
agent opened sits under the closed reply, and "Interrupted" and command output
lines stay in view. Work item cards and forms you already answered fold away. Messages
to and from other agents (a coordinator's thread reports, messages from other
sessions) open no turn of their own: they fold into the "Agent reply" of your own
prompt, so the summary reads as your conversation.
The phone's Summary view looks the same, on a computer on an up-to-date Ghostex.
Pick Summary under More actions > View, where its row shows the
Toggle Summary Mode shortcut (Option+Ctrl+S on macOS, Ctrl+Alt+Shift+S on Windows
and Linux), which switches it from anywhere in that chat and can be changed in
Settings > Hotkeys.
Stash Prompt is in More actions > More: it stashes what is in
the chat box, or, with an empty chat box, opens your stashed prompts; the row
shows how many are stashed. While this chat has stashed prompts, a Stashed pill
with their number sits in the pill strip along the chat box's top edge, after
Resources, Workers and the other pills (before the Links pill); click or tap it
to open the stashed prompts (Saved Prompts on the computer, Saved prompts on the
phone). Alt+S (Option+S on macOS) is the Stash Prompt shortcut in a chat too.
The Maximize chat box button (beside a message of four lines or more, unless your
settings keep it in •••; otherwise it is in the ••• menu) shows the Maximize Chat Box shortcut in its tooltip (Option+Ctrl+M
on macOS, Ctrl+Alt+Shift+M on Windows and Linux), which maximizes the chat box of
the chat you are in, or restores it. The Prompt Editor shortcut (Ctrl+G on macOS,
Ctrl+Shift+G on Windows and Linux) does the same while you are in a chat: it
maximizes the chat box with your text in it, and pressing it again restores it.
As space gets tighter, toolbar buttons move into More actions one at a time:
Note, then Terminal View. The microphone never moves: it always stays right
next to Send. Attaching is the first row under •••.
If the options still do not fit beside the model, they move into More
actions > More; the model pill shortens instead of moving.
Controls return as space opens up; More actions, Dictate and Send or Stop stay visible.
On the phone, More actions > More > Stash Prompt with an empty chat box opens
Saved prompts for this project: tap one to put it in the chat box, or delete it
with its trash button. Tags and editing stay on the computer.
Click the model pill (or, on the phone, the context ring) to open it; hovering does not open either control.
Hover the model pill to see the configured Model & Effort Picker shortcut
(Option+P by default on macOS). Hover the Session Details ring in the
header to see how much of the context is used.

The chat input row has one model pill. It shows the agent's logo, the model, and
after it the reasoning level, for example "Opus 5.6 High". Claude's Opus
comes with a 1M or a 200K context window: picking it from another model always
starts on 1M, and the pill only names the window when it is 200K
("Opus 5.6 High · 200K"). A Claude or Codex chat in fast mode shows a bolt after
the level, on the computer and the phone, and pointing at the pill says Fast
mode on. Click it to open the model picker: a row of agent tabs
with a starred Favorites tab first, in the order of Settings > Agents (only agents
that are turned on there and installed on this computer get a tab, plus the
chat's own agent; the row scrolls sideways when they do not all fit). In a new
chat, before the first message, every agent you can start gets its own tab, a
second Claude such as Claude (work) too, and picking there starts the chat with
that agent; an agent whose models Ghostex can't list has one **Start with**
row and starts on its own default model,
a **+** at the row's right end that opens Settings > Agents (on the phone, the
computer's Agent CLIs) to install or turn on more, the models of the chosen tab (starred ones
first, in alphabetical order, then the rest in their usual order),
and a row of controls along the bottom. Use the brain to choose reasoning,
the bolt to switch Fast mode and the map to switch Codex Plan mode. The chart
bars appear only when you can switch context windows. When space is tight,
the buttons keep their icons and drop the values. Hover to read a value.
Unavailable reasoning and Fast controls stay dimmed. For Claude models the
reasoning list marks High as Recommended, explains Max behind an info icon, and
sets Ultracode apart at the bottom: Claude plans and runs the workflow, for big
coding tasks. Opus 4.6, Sonnet 4.6 and older have no Ultracode. Grok Build's fast model (Grok 4.7
Fast) is not its own row: pick Grok 4.7 and switch Fast mode on or off. Auto, where an agent offers it,
sits at the top of that agent's list, below any starred models. A tab with more
than six models (OpenCode and Pi, for example) has a search field above
the list: type part of a model's name or id ("sonnet", "gpt 6") to narrow it,
with matching starred models still first. Older versions of a model (GPT 6 Sol
once GPT 6.1 Sol is out, for example) sit under Legacy models at the bottom of
the tab; click it (or reach it with the arrow keys and press Enter or Right) to show them. A starred legacy model also stands at the top of the list and stays in this list with its star lit. Codex,
Grok Build, Antigravity and OpenCode's lists come from the agent installed on that computer, so
new models show up without a Ghostex update; Claude Code's list comes from its own
model picker the same way. Ghostex reads a list again when you open the model picker
on that agent's tab (at most once every two minutes), when the agent is updated to a
new version, and in the background every ten minutes. The picker opens at once with the
list it has and changes in place when the read ends, which can take 5 to 15 seconds for
Claude. Antigravity's list is the exception: Ghostex asks `agy models` only once for
each new Antigravity CLI version (never on a timer or when the picker opens, since each
read asks Google on your account). To read a list again right away, click the refresh
button (Fetch latest models): it
sits at the right end of the search field, or, on a short list with no search
field (Claude's, also through a CLIProxyAPI hub), at the right end of the row of
agent tabs. Settings' model pickers have it in the same place. The list updates
in place and keeps your search text; on the tab of an agent whose list Ghostex
keeps itself, the button is dimmed. The OpenCode tab is there in every
thread and lists the models of the providers you set up in OpenCode; an OpenCode
thread lists the ones its own folder can use. Click a row's star to keep that
model on the Favorites tab; hover the info icon that appears on a row to read
what that model is for. Another agent's tab
works the same: picking one of its models switches this chat to that agent, in the
same place and with its conversation (One chat, under Sessions). In a session with
no conversation yet, what you typed in the chat box and a coordinator's waiting first
message stay, and an OpenCode model becomes the session's model as soon as OpenCode
is up. To change a
session's Claude or Codex account, use More actions > More > Switch Account.

The Model & Effort Picker shortcut (Option+P by default on macOS) opens the same
picker from the keyboard, and pressing it again closes it. Up and Down move
through the models, Mode and then the bottom buttons, stopping at the top and
bottom; Left and Right change the highlighted model's reasoning level, which the reasoning button
shows; each bottom button has a letter key, named in its tooltip (R Reasoning, C Context,
F Fast mode, and M opens Mode), except in a list with a search field, where letters search; Tab and Shift+Tab move through the Favorites and agent tabs. Enter applies the highlighted model and level the
way a click does, Option+Enter the way a right-click does (either one closes the
picker, as does clicking a model), and Option+1 to Option+9
jump the highlight to one of the first nine rows without applying it. On a tab
with a search field, typing goes into the field (so the bottom buttons' letters
type instead) and the arrows, Tab and Enter still work on the filtered list.
Escape clears the search, then closes the picker without changing anything. The key reminder along the bottom lists the arrows, Tab and Escape.

New Claude Code and Codex sessions start on the model and reasoning level you
last saved as that agent's default, so the pill names it as soon as the chat
opens; a choice for this session only never becomes the default. Each conversation remembers its own
model and reasoning level: one you wake or resume comes back on what it was
last using, including a choice made for that session only or with `/model` in
its terminal, and its pill shows it as soon as you open it.
If you change an agent's default outside Ghostex (for example with `/model` in
a plain terminal), the next new session starts on that agent's own default and
Ghostex remembers it from then on.

Clicking a model or a reasoning level applies it to this session and saves it as
the agent's default for new sessions. Right-clicking applies it to this session
only and leaves the saved default alone, so new sessions still start where they
did before; waking the session later brings it back on the model you chose.
Settings > Chat > Picking a model (`chatModelPickScope`) swaps the two: set to
This chat only, a click (and Enter) changes only this session and a right-click
(and Option+Enter) also saves the default. The phone's model picker follows it,
putting Use in this session or Save as default first.
Session-only picks work for Claude, Codex (version 0.157 or newer)
and OpenCode: other agents' own model pickers always save the choice as the
default, except Hermes, Pi, and OMP, whose picks never change a default (below).

In a Hermes chat the picker has one tab, named after the bot (for example Harry):
the bot's default model first, then the other models its sessions have used, most
used first. Picking a model or a reasoning level (Low, Medium, or High) types
Hermes' own `/model <model> --reasoning <level>` into the session, with
`--provider` added for a model from another provider. Every Hermes
pick applies to that session only and never changes the bot's config. If Hermes
refuses the model, the picker shows its reason under Not applied; hover a long
reason to read all of it. A new Hermes chat gets the
picker once its first message is sent; until then the pill shows the model with
Change it in the CLI, and you switch by typing `/model` in the terminal.

In a Pi or OMP chat the picker lists every model that agent can use right now,
from all the providers you are logged in to, with each model's provider and id
under its name and only the reasoning levels that model supports. Log in to a
provider inside Pi or OMP with `/login` (a ChatGPT Plus or Pro subscription shows
up as `openai-codex`); new models appear in the picker within a couple of minutes.
Picking a model or a level types Pi's own `/model <provider>/<id>` and
`/thinking <level>`, or OMP's `/switch <provider>/<id>:<level>`, into the
session. Every Pi and OMP pick applies to that session only and leaves the
agent's default alone. If the agent refuses a level, the picker shows its reason
under Not applied; hover a long reason to read all of it.
Until Ghostex has read the agent's model list, the pill shows the model with
Change it in the CLI.

A Pi or OMP chat learns which conversation is its own from Ghostex's Pi or OMP
extension, which Install hooks adds in Settings > Agents. If the agent runs in
its terminal but the chat stays empty, after about 20 seconds the chat says why
and offers Install and restart (adds the extension and starts the agent again in
a new conversation), or Restart when the extension is installed but the running
agent didn't load it, plus Open terminal, where your messages did arrive.
Ghostex finds a `pi`, `omp` or other agent installed with npm even when only
your shell's startup files put it on PATH: in nvm's default Node, fnm's default,
the npm `prefix` set in `~/.npmrc`, `~/.npm-global`, bun and pnpm.

In an Empryo chat the picker lists the models `empryo --list-models` shows for
every provider Empryo has ready, grouped by provider and keyed `provider/model`
(for example `subscriptions/gpt-6-luna`). Picking a model opens Empryo's own
`/models` panel in the session and selects that model there, which also makes it
Empryo's default model, as picking it in Empryo would. Picking a level types
`/effort <level>`, which applies to that Empryo tab. Every model offers off, low,
medium, high, xhigh and max; if the model takes fewer, the picker shows the
levels Empryo offers for it. To start an Empryo session on a chosen model, pick
it on Empryo's tab in a new chat, or run
`ghostex create-agent empryo --project-id <id> --model <provider/model> --effort <level>`:
that session starts on the model without changing Empryo's default, the level is
set as soon as Empryo is up, and your first message waits until it is.

On the phone, tapping the model pill opens the same picker as a sheet, without
keyboard shortcuts. Tap a model to highlight it; the Reasoning button at
the bottom sets its level. Then tap Use in this session, or Save as
default to also make it the agent's default for new sessions (agents other than
Claude show a single Apply button, which saves the default; in a Hermes, Pi, or
OMP chat it applies to this session only; in an Empryo chat it saves the model as
Empryo's default and sets the level for that tab).
Tap the info icon on the highlighted model to read what it is for. The bottom
buttons work as on the computer; long-press one (Claude only) to apply the change
to this session alone. Another agent's tab switches the chat to that agent, as on the
computer.
When a model change holds messages, the phone shows a card above the chat box
with how many are waiting, why, and what releases them. **Pick model** opens the
same model sheet; **Details** shows the diagnostic behind the plain explanation.

In terminal view, an agent terminal's bottom bar shows the same model pill after
the session id; click it or press Option+P to open the same picker there, and
its choices apply to the terminal session the same way. Turn this off with Model
picker in terminal view (Settings > Terminal > Power User Flags, `showQuickModelPickerInTerminal`) to leave the shortcut
to the terminal.

A choice that cannot be applied says so at the top of the model menu, under Not
applied, with the reason. The usual reason is that the agent's own model list
does not offer that model in this session, which it cannot then change for one
session; picking another model clears the message.

Unsent chat drafts are saved automatically. Switching between Chat and Terminal
keeps a saved copy while the text moves, and a late transfer preserves anything
you have typed since. Saving and sync retries happen quietly in the background;
the input only warns if it cannot save on this computer. Open Saved Prompts >
Recovered for unsent text, including interrupted transfers.
Recovered shows one entry per session, with its newest unsent text.
Unsent drafts do not expire after five days, and short drafts remain available.
Inserting recovered text keeps the text already in your input; confirmed sends
retire the submitted draft without clearing a newer one.
Sending a chat message, including a delayed chat send, replaces any text still
in the terminal input. Ghostex checks that the agent's input is ready and empty
before inserting the message; spaces and newlines alone count as empty. If it
cannot confirm this, delivery stops and the chat draft or queued message is kept.
A chat draft you type on one device (your computer or the Ghostex phone app)
shows up in the same chat on your other devices as a Saved draft pill at the
start of the pill strip above the chat box (it shortens to Draft, or just its
icon, when the chat box is narrow). Click (or tap) it to preview the draft, then
choose Use draft to load it into your input, or Dismiss to keep what you have.

Open **Privacy** in Settings > Accounts for **What Ghostex reads**. On an
empty page, Privacy is beside Accounts. On the phone, open Accounts > Privacy. **Claude and Codex sign-ins** asks whether Ghostex may
read them: it uses them to show your usage and limits, switch accounts when one
hits its limit, claim free limit resets, open Claude cloud sessions and use
ChatGPT for voice (Details lists the files it reads). **Allow** keeps all of
that. **Don't allow** turns all of that off, along with the account badges on
sessions and your Codex sign-in on cloud boxes (boxes already running keep the
copy they have), and hides your Claude and Codex
accounts (Grok Build, Cursor, Copilot and Antigravity stay). To turn access
back on, choose **Change access** and **Allow**. Until you choose, Ghostex reads them as
before. **Read chats from outside
Ghostex** (on by default) lets Search by Prompt, Import Chats, Quick Access >
Sessions > External, session search and the Last 30 days chart also use the
chats you had outside Ghostex. Turned off, they use only chats started in
Ghostex, and chats imported earlier are hidden. Both reach your other computers
on this version, even with Settings > Sync off, and both keep your choice when you reset all
settings to defaults. Settings: `agentSignIns`,
`readChatsOutsideGhostex` (only you can change them, not an agent).

Settings > Accounts (its own page in the Settings sidebar, right below Agents)
saves Claude and Codex logins, and shows the usage of Grok Build, Cursor,
Copilot and Antigravity accounts. Its tabs are **Overview**, **Rules** (which
account new chats start on, and what happens at a limit), **Privacy**, **Tools**
(Claude Swap, Codex Swap and other sign-ins) and **Hubs** (CLIProxyAPI hubs). The Overview lists each agent's accounts with which one new chats start on,
and each account shows its 5-hour and weekly usage with reset times, or "Sign in
needed" with **Reconnect** when its login stopped working; usage-only accounts
sit under Usage only. Turned-off accounts (Paused) sit at the bottom.
**Add account** is a two-step wizard: pick the agent from its tiles (Claude and
Codex for chats; Cursor, Antigravity, Grok Build and Copilot for usage), press
**Continue**, then sign in (**Back** returns to the tiles). The line under the
tiles, **Set up a hub**, sets up a CLIProxyAPI hub instead. With nothing saved
yet, the first step is the page itself. After the sign-in, **Account added**
offers **Add another** and **Done**. Every task
(adding an account, a sign-in, an account's details) takes the whole page, with
**Back to accounts** above it. **Manage** on an account opens its details: its
usage bars and reset times, **Edit name & badge**, **Use this account** (Automatically: Ghostex may start sessions on
it and move sessions to it at a limit; Manual (flexible): Ghostex never picks it
by itself, but a chat on it moves to an Automatically account at a limit or when
its login stops working; Manual (rigid): Ghostex never picks it by itself either,
and a chat on it stays on it: at a limit it waits for the reset and says so, and
when its login stops working the chat shows a card instead of moving. A
coordinator on a Manual (rigid) account starts its workers of the same agent on
that account, unless it names another account; workers on a different agent pick
as usual. Paused) and Show usage in the sidebar. **Edit name & badge** opens
both fields under the header with the name selected. The session badge shows
up to two letters or numbers on session icons. Choose **Done** to close the
fields. To change the order, open **Advanced**, choose another login for the
same agent, then **Swap numbers**. Stop chats on both Claude accounts first.
Swapping numbers keeps chats on their original accounts. A Claude account also shows
**claude.ai in Ghostex**: whether its own Browser profile is signed in to
claude.ai for its cloud sessions and the Claude view, with **Sign in to
claude.ai** or **Sign out** (see Claude cloud sessions). Changes save as you make
them. **Start new chats here** changes the default. **Start chatting** starts
one chat without changing that default. With a compatible chat open, **Use in
this chat** switches that chat alone. **Manage** includes Sign in again and
Remove…, which asks first and counts linked saved chats, including sleeping and stopped chats.
While a Native Claude or Codex chat works, the 5-hour and weekly bars of the
account it runs on move as the agent reports its limits, without waiting for
Ghostex's next reading; a Native chat on a login with no saved account shows
those limits in its own session details.
A newly added account starts with Show usage in the sidebar on. The accounts'
usage sits pinned at the bottom of the sidebar by default, as the last thing in
it. To hide one meter, open **Manage** on that account and turn off **Show
usage in the sidebar**. To hide the strip, right-click a meter and choose
**Hide all usage meters**. Point at the chart icon near the bottom of the
sidebar to peek, or click it to pin the strip again. Adding a new account
pins the strip. Resuming a paused account keeps your choice.
Each meter shows the agent's logo, the account's session badge and how much of
its limits is used. A limit that is used up is red. A small round arrow means a
saved limit reset is worth using now: a limit is used up, or the reset expires
within 2 days. The pop-up lists every saved reset. A meter without numbers says
why: **Sign in** when no computer is signed in to the account (click it for the
sign-in), **Offline**, or **No usage**; two grey bars mean Ghostex is still
reading it.
For Claude Swap and Codex Swap, the sidebar and pop-up show the newest readable
limits for the same account across connected computers. The pop-up names the source
when another computer supplied the numbers. If it goes offline, the last
reading stays visible with its age while available. Refresh asks the source
computer. You still sign in separately wherever you want to run Claude or Codex.
On the phone, **Usage > Limits** also shows readings from other computers.
An account signed out on only some of your computers looks the same in the
sidebar. At the top of its usage pop-up, a bar says where it is signed out ("Signed out on 2 of 3 computers"; just "Signed in on 3 computers"
when all is well). Click it for the list of computers: **Sign in** on each one
where it is signed out, and a settings button on every row that opens Settings >
Accounts on that account on that computer. If you don't use the account on a computer, open the account
in Settings > Accounts and press **Don't use there** on that computer under
**Computers**: it is left out until the account signs in there again.
**Use here again** undoes it. When new sessions of that agent start on a
CLIProxyAPI hub, the pop-up shows no computers bar, since you sign in once in
the hub for every computer.
Choose **Paused** under **Use this account** to hide the account from the
sidebar immediately. Paused applies to this computer only; Settings sync never
pauses it on your other computers. Ghostex keeps the login in Settings, stops checking usage
and skips it for new chats and switches. Open chats keep running. If you pinned
it for new chats, Ghostex uses Auto until you resume it.
A sleeping or restored chat moves to another account when it wakes
(your account for new sessions when it works, otherwise an account set to
Automatically with the most room) and carries on the same conversation; with no
account to move to, the wake says the account is turned off. Set it back to
Automatically or Manual to resume with its previous sidebar setting. This is separate from
"Subscription access disabled", which Ghostex sets on its own when Claude
refuses an account.
Reconnect is one click: your browser opens on the provider's sign-in page with
the account's email filled in, Settings shows "Waiting for you to sign in…" (a
box for a sign-in code appears only if the browser shows one, and the sign-in
log stays under Details), and the account shows Connected with fresh usage when
you finish. If the browser signed in to another account, Settings names it and
offers Try again or adding it as a new account. Claude and Codex can keep
several accounts on one computer: choose **Add account**, pick the agent and
press **Continue**, and the browser opens right away. Choose **Open browser
again** if you closed it, or **Finish later** and **Resume sign-in** from
Overview. Signing in to a saved identity keeps one copy and its preferences.
When Claude Swap or Codex Swap isn't installed yet, **Install & sign in**
installs it and then opens the browser. Nothing needs typing first: pick the
account in the browser (Codex needs Codex Swap 0.3.6 or later for this;
Settings offers the update). The new account starts on Use this account
Automatically and shows in the sidebar; the screen after it saved can change
that, start a chat on it, or add another. Chats already running keep their
accounts. Claude and Codex accounts always share chat history between a
provider's accounts, so a conversation carries on with another account when one
runs out. Logins that Claude Swap or Codex Swap already keep on the computer are
listed on the sign-in step with an Add button; the browser then waits for
**Sign in with browser**.
Each computer keeps its own logins. With a remote machine saved in Settings ›
Devices, the **Machine** picker at the top of Settings › Accounts shows another
connected computer's accounts and usage, and you can add, reconnect and set
them up from here: the sign-in runs on that computer ("Signing in on …") while
its page opens on the device you're using. Claude asks you to paste the code the
page shows; Codex shows a one-time code to enter on its page. Reconnect in the
chat's Accounts & limits panel of a session on another computer opens Settings
› Accounts on that computer. When that computer can't be reached, Accounts says
so instead of offering a sign-in that can't work. The phone's accounts screen
works the same way for each paired computer.
**Cursor, Copilot, Grok Build and Antigravity** keep one account per computer
and only show usage: Ghostex never switches a session between accounts of
theirs. Their **Add account** step checks the agent's own CLI on the computer:
signed in, it says as whom and adds that account; signed out, Ghostex runs the
CLI's own sign-in and adds the account when it finishes, and the CLI keeps that
login for its sessions. Cursor signs in in the browser. Copilot shows a code to
type on GitHub's page (with the Copilot CLI signed out, first the CLI's code,
then one more for its usage). A second Cursor or Copilot account is refused:
remove the first one to add another. Cursor and Copilot show their plan's use
of the billing month, labelled Mo (with Cursor's Auto and API split and extra
usage spend, and Copilot's chat and premium requests, on the account's page).
**Grok Build** (Add account > Grok Build) shows the plan usage of the Grok Build
CLI (`grok`) signed in on this computer, the same numbers its `/usage` shows: the
shared weekly limit (7d, or Mo for a monthly plan) with its reset, the plan
(SuperGrok, SuperGrok Heavy), and pay-as-you-go spend and prepaid balance when
the plan has them. A Cursor plan moved into Grok Build shows here too. Ghostex
uses Grok Build's own sign-in and never renews or saves it: when Grok Build is
signed out, Add account runs `grok login` for you and your browser opens; to
change the account, run `grok login` in a terminal. When that sign-in is missing
or has expired, the entry says so with **Sign in**, which runs the same login;
opening Grok Build renews an expired one. A team sign-in has no personal limit to show. The Cursor entry
keeps reading a Cursor sign-in of its own.
**Antigravity** (Add account > Antigravity, on Linux, macOS and Windows) shows the 5-hour and weekly limits of the Antigravity CLI (`agy` 1.5.8 or
newer) signed in on this computer, for Gemini and for Claude and GPT. Ghostex
never signs in to Google or reads a token for it: about once an hour, while the
meter shows, it starts agy in the background with none of your MCP servers,
plugins or skills, and keeps the numbers agy shows its own status line. Refresh
in the usage popup or on the phone reads again at once (at most once a minute);
an agent's refresh waits for the hourly read. Adding it while agy is signed out,
or a signed-out entry's **Sign in**, opens Google's sign-in in your browser, and the entry shows a box where you
paste the code the page's last step shows, then press **Continue**. Its ⋯ menu
has **Switch Google account**, the same steps with another Google account; you
stay signed in to the old account until the new code is accepted, and a
cancelled or failed switch leaves you on it. If Antigravity shows no sign-in
page because it is still signed in, the switch ends and says so: sign out in
Antigravity itself, then press Sign in. Antigravity chats use the new
account too. A sign-in a chat started shows in the same box, so the code can go
in either place. Antigravity works with one account per computer, the one
signed in there. Using Antigravity regularly in Ghostex is safe as per the
latest Google policy (1 December 2026). Switching between several accounts on
one computer isn't recommended, since Google doesn't allow it (unlike Claude
and Codex, which allow several accounts). To use
another account, sign it in on another computer and run a coordinator's
threads there. The phone's Usage page lists the entry too, and the phone's
Accounts screen has **Sign in** for it when Antigravity is signed out (Google's
page opens on the phone; paste the code and press **Finish**). Switch Google
account stays on the computer from start to finish: while one runs, the phone
only says it is happening there. Ghostex never
switches accounts by itself. Updating removed a saved Gemini account (with its
sign-in; the bell said so once). Their usage shows in
the sidebar, on the account's page, and under Other usage in a chat's Accounts &
limits panel on the computer and the phone; clicking one in the sidebar opens
Settings > Accounts. Their ⋯ menu holds Sign in again (Switch Google account for
Antigravity), Pause account or Resume account, and Remove….
On the phone, choose **Manage** to pause or resume a usage-only account, hide
or show its sidebar meter, or remove its saved sign-in from that computer.
**CLIProxyAPI hubs** (the CLIProxyAPI built-in extension, off by default and
switched per computer; turn it on in Settings > Extensions > Built-in, or from a
terminal on that computer, over SSH too, with `ghostex extensions builtin
cliproxyapi on`, or from a computer connected to it in Settings > Devices with
`--computer <name>` (a link made with `ghostex computers add` can't switch it);
only the user can, so an agent asked to turn it on gives the user the command;
nothing about it shows while it is off): **I already have one** in Set up a hub (from the line under Add account's tiles, or **Set up** on the Hubs tab) adds a CLIProxyAPI you run yourself, with its
address, one of its client keys (`api-keys` in its config) and, optionally, its
management key and a name. To have Ghostex set the hub up instead, run
`ghostex accounts hub setup --computer <name>` from a terminal (outside Ghostex
or over SSH; agent sessions can't): it installs CLIProxyAPI on that computer and
runs it as a background service, or takes over a hub already running there as
one (its old config is kept beside it, it gets new keys, old client keys keep
working), turns the extension on and adds the hub on both computers without
printing a key; without `--computer` it sets the hub up on this computer. In
Settings > Accounts > Hubs, **Set up** on the CLIProxyAPI card asks whether you
already run a hub: **Create a new hub** (recommended) runs the same setup on this
or a connected computer, and **I already have one** opens the form above. It
listens on the computer's Tailscale address unless `--listen local`. Ghostex
never copies your Claude Swap or Codex Swap logins into a hub. Both keys stay sealed on the computer and are never synced. With the
management key, the hub's accounts show under it with usage bars, each one gets
a usage meter at the bottom of the sidebar (Show usage in the sidebar in its
pane turns it off), and **Add account** on the hub's pane lets you sign a Claude
or Codex account into the hub directly from your browser: Ghostex on this
computer briefly listens on `127.0.0.1:54545` (`/callback`, Claude) or
`127.0.0.1:1455` (`/auth/callback`, Codex) for a single callback with a 5-minute
timeout, validates the OAuth state, forwards the code and state to the hub's
management API (`/v8/management/oauth/callback` or `/v0/management/oauth-callback`),
shows a confirmation tab once the hub saves the login, and refreshes the hub's
account list. Because the OAuth callback returns to localhost on the computer
running your browser, Add account is available only on that computer (not when
viewing a remote machine). Avoid signing the same account into both a hub and
Claude Swap, Codex Swap, or another direct CLI login at the same time: token
refreshes invalidate each other (`invalid_grant`). A login that is also a Claude
Swap or Codex Swap account shows one sidebar meter. Add
the management key only on the computer the hub runs on: other computers
connected to it show its hub meters too. New Claude and Codex sessions can
start On the hub from the account button beside Claude or Codex in a project
header's chat menu, or every new
session can: pick the hub under New sessions start on (Claude rules or Codex
rules) and the hub balances its own accounts. `ghostex coordinator
start-thread --account <hub name>` starts a thread on it. They run in a
profile folder of their own (`~/.claude-profiles/ghostex-<hub>` or
`~/.codex-profiles/ghostex-<hub>`), so they use their own login and are never
switched to another account. A hub whose account list also holds an
Antigravity, Gemini, Vertex or AI Studio login starts no sessions On the hub:
the launch says which login to remove from the hub (the hub could answer a
Claude or Codex request through it). When every hub account is out of room, the
session waits for the reset the hub names ("cooling down … reset after 1h10m")
and continues by itself. `ghostex accounts hub add --address <url>
--client-key-file <path|->` adds a hub from a terminal on the computer that
uses it, reading keys only from a file or standard input (for example piped
over `ssh` from the hub), never from the command line; `ghostex accounts hub`
lists hubs and their accounts, `update` and `remove` change them, and
`ghostex accounts hub sign-in claude|codex [<hub>]` signs an account into a hub
from the terminal (`--no-browser` prints the page to open anywhere and takes the
address its last page ends on).
`ghostex extensions builtin cliproxyapi off` turns it off again (saved hubs are
kept). Setting: `cliProxyApiEnabled`.
Each Codex login is its own account with its own name and settings, also when
two people sign in to the same ChatGPT Business workspace or one person has
several workspaces; this needs Codex Swap 0.3.2 or later (its Update is on the
Tools tab of Settings > Accounts), and accounts saved earlier keep
their names, settings and sessions.
Quick launch, the main launcher row, and any session started without
picking an account use New sessions start on in each provider's rules (Claude
rules or Codex rules on the Rules tab). The automatic rules only consider accounts
set to Use this account Automatically: Auto (the default) weighs remaining limit against time to reset and
picks the account that can absorb the most usage before any of its limits
resets, Most limit remaining picks the account with the most limit left, Soonest
reset the one whose limit resets first, Most used first keeps draining the
account already in use, and Same as last session reuses the account of the last
session. Every automatic rule puts accounts at a limit last, counting only the
limits the new session's model uses: a model's own window, such as Fable 7d,
counts only for a session on that model. Pick a specific account instead to always start
with it. When the rule finds no account, new sessions use the current CLI login.
A custom agent that brings its own login keeps it: when its command sets
`CLAUDE_CONFIG_DIR` (or `CODEX_HOME` for Codex), or runs your own wrapper
script instead of `claude` or `codex`, Ghostex runs the command as-is and picks
no account for it. The project header's chat menu and the chat list no
accounts for that agent, Switch Account in the sidebar and terminal bar menus
says "Uses its own login", and Ghostex never moves its sessions to an account,
not even at a usage limit. Keep such a profile in `~/.claude-profiles/<name>`
(or `~/.codex-profiles/<name>`) so Ghostex finds its conversations, then choose
Install hook for that agent in Settings > Agents. The Ghostex skill lives in
`~/.agents/skills`, which Codex profiles read on their own; for a Claude
profile, link its `skills` folder to `~/.claude/skills` to use them.
A custom agent that starts Claude Code or Codex through Wally
(`wally claude-code -m <model>` or `wally codex -m <model>`) takes no account
either: Wally runs it on its own key and model.
The Tools tab and the ⋯ menu at the top of Settings > Accounts hold Refresh
accounts, How accounts work, and each account tool, Claude Swap (cswap) and Codex Swap (xswap),
with its version, Update (when a newer release is out, otherwise Check for
updates), Reinstall and Uninstall…, which asks first and keeps saved logins and
shared conversations. Ghostex runs the update with the tool that installed it
(uv or pipx for cswap; Homebrew, Cargo or the installer script for xswap); for
one installed some other way those items are off, so update it the way you
installed it.
When saved accounts need Claude Swap or Codex Swap and it isn't on the computer
(for example accounts that arrived from another computer through Settings sync),
a row on the Overview of Settings > Accounts and on its Tools tab says so, with
how many accounts wait for it and an Install button; those accounts read "Needs Claude Swap" (or Codex
Swap) until it's installed. A failed install says why, with Try again and Copy
details; when Codex Swap's installer needs curl and security certificates on
Linux, the row offers to install them in a terminal.
For now Ghostex installs its own build of Claude Swap on every computer: the
released Claude Swap 1.0.0 plus two fixes that are waiting to be released (sessions
on an account whose sign-in on the computer was lost start on that account's own
saved login instead of stopping at "Login expired", and on Windows no stuck
`git.exe` processes are left behind). Its version ends in `+ghostex`. Install and
Update in Settings > Accounts use it, and Ghostex moves any other Claude Swap on
the computer to it on its own. Once those fixes are released, Ghostex goes back to
the regular Claude Swap the same way.
It is installed with uv; when uv is no longer on the computer, Update, Reinstall
and Uninstall add it back first. A Claude Swap that Ghostex can't update (one
installed with pip, for example) says in Settings > Updates how to remove it, and
Install there then sets up Ghostex's.
On Windows, running Claude sessions keep the installed Claude Swap in use, so an
update, reinstall or uninstall is prepared at once and applied on its own as soon
as they have all closed (after a restart of the computer at the latest); until
then the Claude Swap line says so, offers no buttons, and new sessions keep working.
Before sending a session's first message, use the model menu's Switch Agent CLI
to change between Claude and Codex. The new agent uses its New sessions start
on rule, just like the sidebar agent button, while the terminal and your
unsent chat text stay in place.
Sign-in and usage-limit notices in Claude and Codex chats offer Switch account
beside Open terminal, so you can choose another account directly from those notices.
When a Claude session can't start because its account has no saved login on this
computer, its chat shows a card naming the account with Switch account, Sign in to
that account (it runs `ghostex account-login claude --account N` in the session's
terminal and starts Claude again when the sign-in finishes) and Try again. A message
you sent waits in the chat and goes out on its own once Claude is up. Waking a
session on such an account (or on one Claude refused) moves it to an account
that works first, on the same conversation, unless you stopped automatic
recovery for that session; the session shows the switch like any other.
When any agent's start command ends before the agent comes up (the command
printed an error and the terminal is back at a shell prompt), its chat shows "The
agent couldn't start" with the error it printed, Try again and Open terminal,
instead of waiting at starting. A message you sent waits in the chat and goes out
once the agent is up.
The same works from the command line, for you or an agent: `ghostex accounts`
lists every Claude and Codex account with its state (ready, limit reached, needs
sign-in, refused when Claude refuses its plan or organization), its usage per window with reset times, how many limit resets it has
left and when the soonest expires (`resetCredits` and `resetCreditDetails` in
`--json`), the default for new sessions and the sessions on it; `ghostex accounts status`
prints one line per account with its room, window reset times, available limit
resets with each expiry, and whether an agent may move a thread to it (`windows`
and `limitResets` in `--json`; a reset that only clears Fable's weekly limit is
marked Fable there, in Settings > Accounts and in Usage, `scope` in `--json`, and
a reset with no mark covers all usage), and `ghostex coordinator status usage` prints the
same per-account room, window reset times and limit resets under each agent
(`accountDetails` in `--json`); agents must never spend a limit reset on their own,
and when you ask for one, `ghostex accounts use-reset <number or email> [--agent
claude|codex] [--reset <n>] [--json]` spends one available reset (soonest expiring
by default) and prints the outcome and updated usage reading; `ghostex agents switch-account <session> --account
<number or email>` moves a session to another account and resumes its
conversation there, also when it could not start, and refuses an account that
needs signing in (and a session in the middle of a turn, unless `--force` ends
that turn and sends "." afterwards so it carries on); `ghostex create-agent <claude or codex> --project-id <id> --account <number or email>`, in versions after 11.3.0, starts a new session on that saved account instead of the New sessions start on rule, and refuses one that needs signing in; `ghostex agents reload <session>` stops a stuck session's
agent and starts it again on the same conversation, losing what its current turn
was doing. A coordinator uses them when a thread can't start or gets stuck,
and tells you what it did.
In the chat's More actions menu (under More), and in the ⋯ menu of the bar under a Claude or
Codex terminal view, click Switch Account to open its submenu of saved accounts
with their usage; hovering over it does not open it. Open submenus stay open when you move the
pointer across other menu items, so you can move into them without rushing.
In the chat's Accounts & limits panel the account the session is on carries an Active tag,
and a problem with it (a login that expired or needs signing in, a usage reading that
failed, a limit reached, the account turned off) shows on that row, with Reconnect
when signing in again fixes it. Picking another account there while the chat is
working asks first ("A task is running"): **Switch when finished** (the main
choice) switches as soon as the task ends, and the chat says "Switches to … when
this task finishes" with **Cancel switch** until then; **Restart & switch now**
stops the task and switches at once, keeping the chat history.
Switching a running Claude or Codex session to another account, from More
actions > Switch Account, a terminal notice, or automatically when its account hits a usage limit,
exits the CLI inside its own terminal and resumes the same conversation there,
so the terminal tab and the chat stay open. A session with no conversation yet (a
new thread, or a coordinator before you click Start) has nothing to resume: it just
starts on the new account in the same terminal, keeping what you typed and a
coordinator's waiting first message. Switching dismisses open CLI dialogs
and interrupts the current work until the agent exits, then resumes your saved
conversation on the selected account. For a Claude background session,
switching stops that conversation and its remaining jobs before resuming its
saved history on the selected account. A card in the middle of Session Chat,
over a dimmed conversation, shows the current and selected accounts, their usage
percentages (including Claude's Fable limit), and the switch progress. Renamed
accounts appear as email - name; accounts without a custom name show just their
email. Hide emails also applies to these labels. The card stays
until the new account is confirmed and the conversation is ready on it, then
briefly confirms success, or shows a failure with Retry switch and a close (X)
button in its top-right corner that dismisses it everywhere. On phones and
narrow chat panes the card uses a compact layout with one row of usage pills per
account and a short vertical step list.
A manual switch waits for your next
message without sending anything. An automatic switch sends a "." to continue
the interrupted work once the new account is ready. If the chat stays idle with no
answer for a minute, Ghostex sends it once more; after that the chat shows **This chat
didn't continue** with **Continue** and **Dismiss**, a red dot in the sidebar and a
bell notification. Stop always ends it. When Ghostex itself restarts in the middle of
a switch, the chat carries on by itself if Resume sessions after a restart or power
loss is on, and shows that card if it is off. Configured recovery after
errors can also continue work on the same account.
Whether a session keeps going at a limit comes from When an account hits its
limit in the provider's rules in Settings > Accounts: Switch accounts (the
default) moves the session to another account set to Automatically, Wait for
reset picks up on the same account when its usage resets, and Do nothing leaves
the session stopped. With Switch accounts, Try first picks which account Ghostex
tries first. Every Claude and Codex session follows those settings as they are now,
including sessions that are already open, forks, and restored sessions, so a
change there applies everywhere at once. To make one session behave differently,
open More actions > More > Switch Account and click Customize under Keep going at a
limit; Use session defaults returns it to the Settings values.
A message sent to a Claude or Codex chat at its usage limit, by you or by another
agent, waits in the chat with **Waiting for an account** and goes in, in order, once
the chat has moved to another account or its limit has reset. **Send now** on the
message sends it anyway. With Do nothing, messages don't wait: they are sent as
usual. After Stop, waiting messages stay where they are until you press Send now or
write to the chat again.
After you use a reset, the sessions waiting on that login's limit continue by
themselves: Ghostex stops the turn each one is stuck in and sends it one Continue,
the coordinator before its threads. That happens when a reset used from the
account's usage panel (or by Auto-redeem) succeeds, and when a saved account's
usage reading drops below 100% before its reset time. For a login Ghostex does
not track (no saved account, or one served through your own proxy), Autopilot
reads the reset time from the agent's own limit message (both "resets in ..."
and clock times such as "resets 3pm (Europe/Berlin)") and carries the session
on right after the reset when no saved account can take over (unless the
session's account policy is explicitly set to Do nothing), then tells the
coordinator its threads resumed. Sessions on Wait for reset also use that reset
time; sessions set to Do nothing, or on Switch accounts with Autopilot off,
stay stopped and you can press "I reset it, continue" on the usage-limit card
to carry them on yourself. A Codex that reaches
its API through a local proxy shows the proxy's "last status: 429" as this same
usage-limit card; if your proxy keeps the old limit after the reset, restart the
proxy first.
When a Claude or Codex turn ends on a lost connection or a server error (such as
"API Error: Can't reach the API server"), the chat shows it as a card at the
end of the chat (also when Codex only shows the error on its screen) and
Ghostex resumes the turn by itself once the network is back, after 5s, 15s, 1m,
2m and 5m, then on the slower schedule; the card's Retry now and Stop retrying
buttons override it, and Retry after temporary errors in Settings > Accounts
turns it off. If all five quick retries fail, Ghostex stops retrying without
getting past the error, or retrying is switched off while the error stands, the
bell gets one Failed notification for that error, and only one even if the agent
reported the same error itself, until you send the agent a new message (from the
chat, or by typing it in the agent's terminal) or it works normally for a minute;
Ghostex's own retry messages do not count as new. When Ghostex moves the session
to another account by itself, that is still the same error; picking another
account yourself starts over. A usage limit and Stop retrying never send one.
A sleeping session whose account is already at its limit wakes on another
account that has room. When no account set to Automatically has room, the
session's chat says so for the model it runs ("No account has room for Fable
5.2"), names in one sentence why each other account is out (for example "ST's
Fable limit is full and SP is manual only") and when it continues on its own,
including an account turned off on this computer ("is turned off here", with
Turn on), one added from another computer but never signed in on this one
("isn't signed in on this computer", with Sign in, which opens Settings >
Accounts on its sign-in), one set to manual only that has room ("has room
but is manual only", with Use it for this session) and one signed in whose
usage can't be read right now ("has no usage reading right now", with Switch
to); accounts are named by the short name you gave them in Settings >
Accounts, or by their email when they have none. An account you marked as not
used on this computer is left out. The bell gets one
notification; both go away once the session switches or
resumes. The Accounts & limits popup's waiting box says the same. When another
model has room on an account, the card's main button continues there ("Continue
with Opus 5.6 on ST"), switching the account and the model together. A Fable
session first moves to another account with Fable usage left; when none has
any, it continues on Opus at the same effort on an account with room by itself,
unless Continue on Opus when Fable runs out is off in Settings > Accounts >
Claude rules. It never picks an account set to manual only, and it stays on
Opus until you pick Fable again. Setting: `claudeFableFallbackToOpus`.
Account sign-in terminals open in the active local project's folder and appear
under that project. Before a first project is chosen, sign-in uses the home folder.
When a newer usage reading cannot be fetched for a Claude account, for example
while the usage service rate limits checks for an hour at a time, Settings >
Accounts, the account usage popup, and the chat's Switch account rows show the
last reading with its age ("Usage is from 3 hours ago") and Ghostex keeps
retrying on its own. Automatic switching and the New sessions start on rule
skip that account until its usage refreshes. A login problem shows what to do
instead, such as "This account needs to sign in again. Reconnect it." A login
whose access is only waiting to renew (a session running on that account renews
it the next time it is used) is not a login problem: the account stays usable,
its row says so without a Reconnect button, and a usage reading from the last
ten minutes still counts for automatic switching.
A newly added account starts set to Use this account Automatically; set it to
Manual (flexible) or Manual (rigid) in Settings > Accounts to keep that account
out of automatic switching.
When Claude says "Your organization has disabled Claude subscription access",
or "Claude Code can't use your Claude subscription" (a payment past due or a plan
that ended), that account cannot be used right now: Ghostex never retries on it
but takes it out of automatic switching (the account shows "Subscription access
disabled" with the reason), and the next message you send to a session on it
first moves the session to the best account set to Automatically, resuming the
same conversation; a chat on a Manual (rigid) account stays on it and its card
says why. When the rules say Switch accounts or Wait for reset, Ghostex
moves the session by itself and continues the message that failed. With no other
account to move to, the chat shows one card asking you to renew the plan or add
another account. Set it back to Automatically, reconnect the account, or pick it
for a session when it works again; a reply on it also brings it back by itself.
When a session's login stops working mid-conversation ("Login expired · Please
run /login"), the chat's sign-in card offers Reconnect beside Switch account.
For a session on a saved account it opens the same browser sign-in as that
account's Reconnect in Settings (or skips it when the account's saved login
has already worked again since the error), and when you finish, the session (and any
other session on that account showing the same card) restarts on its own
conversation, so you don't retype anything. The account shows Sign in needed in
Settings > Accounts and `ghostex accounts` from the moment a session reports
the error (also when a chat can't start because of it), and new sessions and
automatic switches skip it until it signs in again or one of its sessions
answers again. Signing in again also restarts the chats Ghostex had stopped
restarting because of the expired login. A Claude session on its own login
(not a saved account) gets Reconnect as `/login` typed into Claude, whose
sign-in steps then show in the chat.
A chat whose agent (Claude Code, Codex or Antigravity) isn't signed in
on the computer's own login, not a saved account, says so with **Sign in**,
which opens the agent's own sign-in page in the browser on the computer, also
when you press it on your phone. The card then shows **Finish signing in**
with **Cancel** (and the page's link on the computer, for when the browser
didn't open). Once the agent is signed in, the chat restarts by itself and your
held message goes out; a Native Claude Code or Codex message that failed
because the agent was signed out is sent once more. If you cancel, the sign-in
fails, or the browser stays open for 15 minutes, the card says **Sign-in didn't
finish** with **Try again**. A Terminal-based chat showing Antigravity's own
sign-in menu gets **Sign in** too, which picks the browser sign-in in that
menu; Codex's sign-in menu is answered in Terminal view.
A message you send while the chat is signed out is kept, not lost: it shows in
the chat with **Not signed in** ("Sends once you're signed in") and goes out
by itself once the agent is signed in again (on a saved account, once the
account is ready). Typing `/login` in a Terminal-based Claude chat goes
straight to Claude and starts its sign-in; in a Native chat, use the card's
sign-in button instead. To find a message you sent earlier in a chat, click
the empty chat box and press the Up arrow (on the computer you sent it from;
it brings back messages that never reached the agent too), or open the
History pill above the chat box for the messages the agent received.
Reconnecting a Codex account works while that account's sessions keep running.
When Codex still has to stop first, Settings lists the sessions in the way and
offers Pause sessions and continue; paused sessions stay in the sidebar and
resume when you open them.

Hide emails in Settings > Interface > Broadcast Mode keeps the first and last characters before
`@` and shows the same `•••••.•••` for every domain, with no blur effect.
It also masks email addresses in the Chat
Status Line below the chat box, the Session details panel, and the Customize
session details dialog's previews and hover text. It also covers account choices
and selected dropdown values, account setup and reconnect fields, and account
errors and recovery messages in Settings, launchers, and the account usage popup.

Broadcast mode (Settings > Interface > Broadcast Mode, `ghostex settings open
--tab broadcastMode`, a page that also lists what is hidden and what still shows; Toggle
Broadcast Mode in the command palette, where you can also give it a hotkey, or
`ghostex broadcast on`; it was called Screenshot mode) hides what is private on
screen while you stream, record or take screenshots. It masks emails, keys and
tokens (keeping their kind, like `sk-ant-••••••••`), IP addresses, JWTs,
`NAME=value` secrets, secret link parameters, hosts and SSH users, pairing
codes and share passcodes, account names (shown as "Account" and a number; the
account's badge of up to two letters or its number stays on the agent logo) and
your user name and home folder (shown as `~`); computer names stay. It covers
Settings, the chat (your prompts, tool output and diffs, the chat boxes while you
type, where a masked value can't be opened with a click or hover, and pill
hovers), Inbox, Search by Prompt, notifications and toasts, terminals (every
character keeps its cell, and a value split over two wrapped lines is still
caught), the Files view (`.env` and other secret files stay covered until Show
this file; values are masked in text, tables, JSON and search), the Changes
view, the Agents Hub (a config or MCP file holding keys is covered until Show
this file) and Live pages' text. Web pages (the
Browser and popped-out tabs, the Code tab, Claude and the other built-in sites,
Claude cloud chats, Work and extension views) stay covered until you press Show
this tab; pages on localhost always show. Live page pictures are hidden and none
are taken. It also hides the account tiles and your other workspaces. To see a
hidden value, turn Broadcast mode off; there is no
hover or click reveal. Masking is only on screen: agents get the real text, Copy
copies the real text, and files and logs are unchanged. It can't catch
everything: pictures, other apps and passwords that look like words still show.
A red Broadcasting pill shows in the header while it is on; click it and pick
"Turn off for now", or "Turn off and stop turning on automatically". It is off
by default and syncs to your other computers and your phone. In phone apps newer
than 14.0.0 the phone hides the same things in its own screens, terminals (on an
iPhone the whole terminal is covered) and chat box while it is on, and has the switch
in its Settings > Privacy & Analytics. It turns on by
itself while Ghostex shares this computer's screen (Remote screen) and while
your phone records or mirrors its screen, and then off again when that stops,
unless you changed it in between; "Turn off for now" lets it turn on again the
next time. To stop that, turn off "Turn on Broadcast mode automatically" in
Settings > Interface > Broadcast Mode (`broadcastAutoOn`, on by default); then a click
on the pill turns Broadcast mode off right away. While it is on, each agent turn
carries a one-line note asking the agent not to print keys, emails or IPs in
full. An agent can turn it on or off with `ghostex broadcast on|off` or
`ghostex settings set screenshotMode true` (or `false`), and check it with
`ghostex broadcast status`.

Customize session details, the button under Limits in the Session details
panel, opens a dialog whose rows are grouped under Usage & cost, Context &
cache, and Session, with the rest folded under More: the search field at the
top finds a row by its title, description, or current value; star a row to pin
its value to the Chat Status Line under the chat box, and drag the starred rows
to arrange them. The Chat Status Line is off until you turn it on in Settings >
Extensions. Every row holds one value, for example Cost, Session
time, and API time, or 5h limit, 7d limit, Model limit (such as Fable), 5h
reset, and 7d reset, read from the session's saved account, or from the agent
itself when the session has no account.
Hermes chats offer Context used, Cost, Tokens, Session time, and Model, read
from Hermes itself; Hermes reports no 5h or 7d limits. A Hermes chat also names
the bot it talks to (for example Harry) before the model, and a chat with the
default Hermes profile reads Hermes.
Claude Code, Codex, and Hermes keep separate choices.

Related settings: `hideAccountEmails`, `preferredAgentInterface`, `sessionChatTheme`,
`sessionChatFontFamily`, `sessionChatCustomTranscriptWidthEnabled`,
`sessionChatTranscriptWidthPercent` (Settings > Chat Transcript shows them as one Transcript width
slider that reads Auto until dragged; a percentage is the widest the transcript gets, taken of
the window, so a side panel you open takes the empty space beside it first), `sessionChatDetailedView`,
`sessionChatFileEditPreviews`, `sessionChatMutedThinking`,
`sessionChatConfirmEscapeInterrupt`, `chatEnterSends`,
`terminalViewWidthMode` (`match-chat` makes the terminal body the same width
as the chat transcript), `terminalWidthApplyToCommandPaneTerminals`.

## Terminal

On Windows, Settings > Terminal > Windows environment selects native
PowerShell projects and agents or Linux projects in WSL. PowerShell is the default;
an explicitly saved WSL choice is preserved. PowerShell uses Windows folders and
installed Windows agent CLIs without requiring WSL. Switching environments opens a
restart dialog: choose **Restart now** to apply the change or **Later** to keep
working until the next app restart. Projects and running sessions remain in their
original environment. Native sessions stay alive when the app closes or gxserver
restarts. The VS Code view uses the same environment: native Windows folders in
PowerShell mode and Linux folders in WSL mode. The matching editor downloads the
first time you open the VS Code view. Sessions and agents on Windows always run with
standard user rights, even
when an administrator account connects over SSH, because Codex refuses to run as
administrator. For a single command that needs administrator
rights, turn on `sudo` in Windows Settings > System > For developers and run
`sudo <command>`, then approve the prompt on the Windows desktop.
Native Windows terminals use PowerShell 7 when it is installed (in Program Files,
your user folder, from the Microsoft Store, or anywhere on PATH; a stable release
is preferred over a preview) and Windows PowerShell 5.1 until then, so nothing
breaks on a computer that only has 5.1. When only 5.1 is present,
Settings > Terminal shows a **PowerShell 7** row with an **Install PowerShell 7**
button that runs `winget install --id Microsoft.PowerShell --source winget`
(Windows may ask you to allow the installer; without winget the row links to
Microsoft's download page). New terminals and agents use PowerShell 7 right after
it is installed; terminals that are already open keep their shell.
Keys: `windowsTerminalBackend`, `windowsWslDistribution`.

Terminals are embedded Ghostty surfaces with their own config file, separate
from the Ghostty app: Ghostex never reads or changes Ghostty's own config. Font,
theme, cursor, padding, scrollback, clipboard, and scrolling are Settings rows
(Terminal; the font, its weight, line height and letter spacing on Text & Fonts; the
size on Size & Zoom; the theme, palettes and background on Themes) and are written into Ghostex's terminal config
(`~/.config/ghostex/ghostty/config.ghostty` on macOS and Linux,
`%APPDATA%\Ghostex\ghostty\config.ghostty` on Windows). The Ghostty settings
actions row applies the recommended set, resets the defaults, opens the Ghostty
app's config or Ghostex's terminal config, and has **Import from Ghostty**, which
copies your Ghostty fonts (family and fallbacks, size, weight, bold and italic
families, font features), line height, letter spacing and cursor style into
Ghostex; it never imports the theme or colors. Bold text is drawn in a heavier
font while **Bold text uses a heavier font** (Settings > Text & Fonts > Power User Flags) is on (the default); turn it off and
bold text keeps your normal font weight, so it stands out by color only.
Ghostty's own bold lines in Ghostex's terminal config work too, and the two
weight lines take priority over that switch: `font-style-bold = false` keeps bold
at the normal weight, `font-variation-bold = wght=500` picks the bold weight, and
`bold-color = bright`
draws bold text in the bright version of its color (`bold-color = #ffaa00` uses
that color instead). When you first updated to this
version, a terminal look Ghostex had been taking from your Ghostty config was
copied into Ghostex's terminal config once, so nothing changed; the old "Ghostex
managed terminal settings" section in Ghostty's config was left in place and you
can delete it. Command-click opens links (Ctrl-click on Windows and Linux).
A program can show any text over a link, so a link that opens another app
rather than a web page, an email or a file (such as `vscode://`, `slack://` or
`ghostex://`) shows where it goes and asks "Open a link in another app?" first;
Cancel is the default, and Open hands it over. A link printed in a terminal on
another computer still opens on this computer, and the question says so.

Terminals on the computer draw pictures that programs show with the Kitty
graphics protocol, as Ghostty does: agent CLIs that print diagrams or charts,
image viewers, and TUIs that place pictures with Unicode placeholders. Pictures
scroll with the text and go away when the program deletes them or clears the
screen. Programs must send the picture's data in the terminal output (the usual
way); pictures a program asks the terminal to read from a file are refused, and
programs then send the data instead. The web terminal doesn't draw pictures yet,
and a picture already on screen is gone after Ghostex reattaches to the session.
Cmd+V pastes images as previewable links. On Windows and Linux, Ctrl+V pastes
outside a terminal; in a terminal Paste is Ctrl+Shift+V, as in Ghostty, and
Ctrl+V goes to the program there (an image on the clipboard still pastes as a
link). Ctrl+Shift+V pastes from the client computer's clipboard, including into
a remote terminal. Change or clear either Paste key in Settings > Hotkeys. Shift+Insert also pastes, in terminals
and in text fields such as the chat composer and dialogs. On Linux, Ctrl+Shift+V
also pastes and Ctrl+Shift+C copies in those text fields, so Omarchy's Super+V
and Super+C and Superwhisper dictation reach the chat box. A configured hotkey
using the same chord takes precedence. In an agent's terminal prompt, use
Prompt Editor in the terminal toolbar, Ctrl+G on macOS, or Ctrl+Shift+G on
Windows and Linux (in chat view the same shortcut maximizes the chat box) to open the Ghostex prompt editor or your machine default
editor for long prompts. Remote sessions open it in that computer's VS Code view.
The agent must be at its prompt and support an external editor; an idle shell
does not provide that agent prompt-editor action. The Ghostex editor uses the
same text editing controls as the chat composer, with F1 commands, find/replace,
undo/redo, and image previews. Cmd+S/Ctrl+S or Ctrl+G saves and closes it; Cancel
leaves the original prompt unchanged. In remote Code, auto-save is off for prompt
files. Save your edits, then close the prompt file to return to the agent. To
cancel, close it without saving and choose Don't Save if asked. Dev Servers detects
localhost URLs from output and lists them in the Dev servers panel (the rail's ⋯ menu).

Codex 0.157 and later draw the conversation full screen by default, so its
terminal keeps no scrollback of its own. The mouse wheel, PageUp and PageDown
scroll Codex's own view, dragging selects text inside Codex (Codex copies it when
you let go), Shift+drag makes a normal terminal selection of what is on screen,
and Command-click still opens links in Ghostex. Stop in the chat works even while
you are scrolled up or have text selected. To go back to the terminal's own
scrollback, type `/tui` in Codex, choose Scrollback, then restart the session
(Sleep and Wake it, or Full Reload).

Terminals follow the app theme by default. Settings > Themes holds Appearance,
Chat theme (under Chat colours) and Terminal theme (under Terminal colours, with the palettes).
Terminal theme can override the app with Light, Dark, or System. The palette
selectors show the theme set in Ghostex's terminal config, including separate light
and dark selections when configured. A single theme is used for both appearances
unless you select a separate light palette. New installs start
with Ghostex Everforest Light in light mode and Ghostex Nord in dark mode; a palette left to
the terminal config falls back to GitHub Light or Ghostex Kanagawa Dragon when the
config sets none. All open terminals refresh automatically when their
app, system, or terminal theme changes, including idle terminals and terminals in
inactive projects. The appearance override and light palette apply to Ghostex only.

Terminal background (Settings > Themes > Terminal colours) is Follow theme by default: the
terminal palette's own background color. Choose Black / white for pure black behind dark
terminals and pure white behind light ones, or Custom color to pick your own for both
dark and light mode.

Terminals are see-through only while the window is: turn Transparency on in the setup
(Settings > Themes > Window transparency; it starts off on Windows, and on in both setups on
macOS and Linux, paused while the theme has an artwork). Terminal background opacity (Settings > Themes > Terminal colours, shown
while Transparency is on) then sets how much of the work area's tint terminals keep: 100%
matches the rest of the work area, lower shows more of your desktop through them. Terminal
background image, in the same group, draws a picture behind terminal panes. The window's Blur (on Windows with Fully transparent,
the Acrylic, Plain blur or Off choice) is set on the Themes page only (Settings > Themes >
Window transparency). Ghostty's own `background-opacity`
and `background-blur` lines in the terminal config do not change Ghostex's panes.

On macOS, Terminal shaders runs the `custom-shader` files from
Ghostex's terminal config over its terminal panes, in the order the config lists them.
Turn it on in Settings > Extensions > Beta (`terminalShadersEnabled`). While it is on, terminals use the background color and
opacity from Ghostex's terminal config, so Terminal background and its color are
hidden. Shader animation follows Ghostty's `custom-shader-animation`. Turn the switch
off to go back to normal rendering; running sessions keep going. If a shader file
does not compile, terminals keep their normal look. Windows and Linux are not
supported yet.

The Monospace font (Settings > Text & Fonts, `terminalFontFamily`, default
JetBrains Mono) sets one font for terminals, code in the Files view, diffs, code
blocks, inline code and tool output in chat. Its list shows the monospace fonts
installed on this computer; type any other name or a Ghostty list in its search
field. The App font and the Monospace font each take effect when you press Apply:
every window redraws at once, nothing restarts, and the preview under them shows
your pick first, with a sample of your message, thinking and a reply that also
follows Text strength and Show thinking in grey. Terminals on remote machines
follow it, because this computer draws them. The phone keeps its own fonts.

Related settings: `terminalFontFamily`, `terminalFontSize` (with `interfaceScalePercent`,
Settings > Size & Zoom), `terminalGhosttyTheme`, `terminalColorScheme`, `terminalGhosttyLightTheme`,
`terminalBackgroundMode`, `workspaceBackgroundColor`, `terminalBackgroundOpacity`,
`windowGlass`, `windowGlassBlurRadius`, `windowGlassWindowsBlur`, `terminalCursorStyle`, `terminalPane*PaddingPx`,
`terminalScrollbackLimitMb`, `terminalCopyOnSelect`, `promptEditorBackend`,
`terminalDevServerDetectionEnabled`, `terminalShadersEnabled`.

## Agents, actions, and orchestration

Agents are the launch buttons per project: Claude Code, Codex, Grok Build,
OpenCode, Pi, Antigravity and more are built in. Cursor CLI is retired, because Cursor's terminal agent is now part of Grok Build: an open
Cursor session keeps running until you close it, then stays in the sidebar as
history (searchable and exportable) and isn't reopened. A default agent of Cursor
CLI becomes Grok Build when Grok Build is installed, otherwise Claude Code, also
when settings sync brings it from another computer. Settings > Agents no
longer lists Cursor CLI. Once no Cursor session runs, Ghostex takes its
own hooks and status line out of `~/.cursor` and leaves your Cursor settings
alone. Ghostex does not uninstall Cursor CLI. Gemini CLI is no longer
supported (Google refuses its sign-in for individuals); Antigravity runs
Google's Gemini models instead. An older Gemini CLI session stays in the
sidebar, but Ghostex no longer resumes its conversation or tracks its activity. In Settings > Agents every agent has a
switch: turn on the agents you use and they appear in a new chat's agent list
(Option+A), a project header's chat menu, and on your phone; drag the rows to set their order.
Turning an agent off keeps its settings and its place, so turning it back on
restores it. Agents you turned off but used before stay dimmed in the list;
agents you never used wait under More agents, where one click turns one on.
Turning on an agent whose CLI is missing offers its install right in its row;
when the CLI is already there, Ghostex asks once whether to turn on its session
resume hook (Install the hook when I turn on an agent, in the page's Power User
Flags, skips the question). An agent that is on shows on its own row when
its CLI is not installed or its resume hook is off, with the button that fixes
it; for the agents you have used, a line above the list sums these up, with Fix
all. An available CLI update shows as Update available on its row. The first time
you open the page after using Ghostex for a while, it offers once to turn off
the built-in agents you never used; nothing turns off by itself. Add custom
agent, at the end of the list, adds your own command or a variant of a built-in
agent: Works like gives it that agent's logo, chat view, resume hook and
permission handling. A custom agent that works like OMP runs its own Command in
Native mode too (`omp --profile work` starts `omp --profile work acp`), and it starts
on the model its command picks, not the last one picked for OMP. A custom agent
that works like Claude and whose command starts your own wrapper (a program not
named `claude`, for example an account switcher, `~/bin/claude-work`) runs that whole command in
Native mode too, with its variables and flags, followed by Claude's Native
flags, so the wrapper must pass its arguments on to `claude` and print nothing
of its own. A shell alias or function can't run there, so make it a script and
give its full path. Other agents use their own Native start, which skips a
custom agent's wrapper or extra flags. A custom Claude agent keeps the `CLAUDE_CONFIG_DIR` its command
sets in Native mode too (`CLAUDE_CONFIG_DIR=~/.claude-profiles/work claude`), so a
separate Claude profile, with its own login, rules, hooks, skills and memory, runs
Native; when the command starts `claude` itself, other variables in front of it
are still skipped there. In a remote computer's project, a custom agent starts as
the built-in agent it works like (or whose command it runs), with that
computer's own command; a custom command that is no built-in agent runs only on
this computer. Custom agents can be turned off, or deleted from their
expanded row; built-in agents are only turned off. An agent you ask can add a
custom agent that runs a built-in agent's own CLI with a model and an effort,
and set those on an agent that already runs that CLI; it can also rename an
agent, turn one off and reorder the list. These are yours to do here, from your
own computer or phone: a command with your own script or wrapper, a path, a
variable or other flags, changing an agent's icon, and deleting a custom agent.
An agent asked to do one of these for you is refused and told to ask you. Expand an agent row to edit
its name, command, permission mode, **Default model** (the same picker as a new
chat, showing only that agent: its model and effort, `agentDefaultModels` and
`agentDefaultEfforts`, override the last model picked in chat for new chats and
threads of that agent) and default view, duplicate it as a custom
agent, install or update its CLI, see its installed version (and the newer one
when available) and command output, or open its Install docs link. For agents
that support Native mode (Claude Code, Codex, Antigravity, OpenCode, Grok Build,
Hermes Agent, Pi Agent, OMP, Kiro CLI and Muse Code), the row also offers
**Session mode** (`agentSessionMode`): **Native** (default on new Chat-first installs;
structured host inside `zmx` that is faster, more stable, and survives Ghostex reloads
without terminal scraping) or **Terminal-based** (the agent's own app in a terminal, with
instant switching between Chat and Terminal; fully supported). Existing installs and
Terminal-first new installs keep their existing mode (existing installs see the one-time Native mode prompt).
A saved model follows new versions: when the agent on this computer offers a newer version of the
same model (Opus 5.6 after Opus 5.5, GPT 6.2 Sol after GPT 6.1 Sol), the Default model, the last
model picked in chat, and the models saved for coordinators, thread setups, Autopilot, automations,
GBots and titles start on it, keeping 1M context and the effort (or the nearest level the new
model has). It never switches to another model family or a preview, and on a CLIProxyAPI hub it
waits until the hub lists the new model. Chats already running or resumed keep their model, a
model typed with `/model` or `--model` runs as typed, and the saved choice itself is not
rewritten. Turn it off with **Follow new model versions** under Defaults
(`agentModelsFollowNewest`).
An agent set to Native needs no session resume hook, so its row and expanded panel
show nothing about hooks, starting it never asks for one, and `ghostex agent-hooks
status` lists its hook as not needed; switching it back to Terminal-based brings them back.
Rewind to here works in Native Claude Code and Codex chats too: the agent goes back to
before that message, the message returns to the chat box for editing, and files stay as
they are. Native Antigravity chats do not offer it, because Antigravity has no way to go back.
Native Antigravity chats need Antigravity CLI 1.5.1 or newer (older versions offer
Claude and GPT only to some editors, and Ghostex always says it is Ghostex); on an
older one, or one whose version Ghostex can't read, the chat stops before it starts
and asks you to update Antigravity to 1.5.1 or newer (Settings > Updates) and try
again, or switch to Terminal-based.
A Native Codex chat's `/` list offers only `/compact`, `/btw`, `/side` and `/mention`; the other
Codex commands need Terminal-based mode.
A Native Codex chat's Fast mode and Plan mode (the options menu) work as they do in
the terminal: Ghostex sends both to Codex with every message. Plan mode starts off in
a new chat and after the chat restarts, and turning it off leaves the Mode list's
approval level as it was. From the CLI:
`ghostex select-session-chat-model <session> --mode plan|default` and `--fast-mode on|off`.
On a Native Codex chat `--mode default` only turns Plan mode off; it does not change
what Codex may do. To make the chat ask before edits and commands use `--mode ask`
(the other levels are `auto-edits`, `auto` and `full-access`).
With Agent approvals on Keep default, a Native Codex chat runs in the sandbox your own
Codex config asks for in that folder: `sandbox_mode` or `default_permissions` from your
`config.toml`, and from a project's `.codex/config.toml` once Codex trusts that project.
With neither set, Codex gives a folder it has never trusted a read-only sandbox, and so
does the chat. On a managed computer the organization's allowed sandbox modes apply as
they do in Codex: a mode they do not allow becomes read-only.
In No project and gbot chats, where Ghostex also hides your secret folders, the chat
starts on the matching one of Ghostex's own profiles (read-only, workspace or full), or
on your own profile with those folders hidden. A `.codex/config.toml` inside the chat's
folder counts here as it does in Codex, once Codex trusts the folder: it can tighten the
sandbox and it can widen it. One that sets `sandbox_mode = "danger-full-access"` gives a
gbot chat a writable home folder and the network, and one that names or adds to a
permission profile is followed too. Codex trusts a folder by itself the first time a chat
may write there, so treat a config file in a gbot's folder like your own. With
`sandbox_mode = "workspace-write"` (or nothing set in a trusted folder), your
`[sandbox_workspace_write]` settings count too: its network access, extra writable
folders and temporary-folder exclusions (an extra folder is left out when it is one of
the secret folders, does not exist, or is named through a link the chat could change). A gbot API chat keeps its own two profiles
(read-only, or its folder and the network) whatever the file says. Ghostex's list of
secret folders applies on every one of these levels: a config file cannot take a folder
off it. Where a chat may write your home folder (a No project chat that is not
read-only, a gbot chat on the full profile, or a Codex config of yours that makes the
home folder writable), that list is a guard, not a wall: a file the chat leaves in your
home folder can run later outside the sandbox, when the next chat or terminal starts.
This is about the sandbox
setting only: MCP servers a project's config defines still start as Codex starts them,
outside the sandbox, once Codex trusts the project.
When an MCP server fails to start, one of your hooks stops a reply, or Auto mode's
reviewer denies a command, a Native Codex chat shows a card that says so, with the
server's error, the hook's reason or the reviewer's words under Details.
When Codex cannot report its sandbox settings for one of these chats, the chat starts
read-only and a card says so; Mode in the model list changes it. The same happens when a
permission profile of your own has a writable folder that Ghostex cannot keep in place
(one named through a link, or not there yet), or when the chat's folder is reached
through a link kept where that profile lets commands write.
Claude in Chrome is on for every Claude Code chat: Native and Terminal-based, new, resumed and forked chats, coordinator threads, GBots and helpers, on every account, whatever that account's own Claude Code setting says. Ghostex starts Claude with `--chrome`, so Claude gets the Chrome browser tools while Chrome runs with the Claude in Chrome extension; without the extension, or with Chrome closed, chats start and work as usual. To turn it off for every chat, turn off Claude in Chrome in Settings > Agents > Claude Code (a Power User Flag; Experience > Advanced shows it); Claude then starts with `--no-chrome`. Only you can turn it back on, there. It applies to chats started or resumed after you change it. Chats in a box, a coordinator itself, and Claude CLIs too old to know `--chrome` start without it. Setting key `claudeInChrome`. `ghostex agents create --chrome` and `coordinator start-thread --chrome` are still accepted and change nothing.
Muse Code (Meta's coding agent, the `muse` command) runs Native too: its chat shows replies,
reasoning and tool calls as they arrive, its approvals and questions open as cards in the chat,
and its model and reasoning effort are picked in the chat. Ask and Auto-edits let Muse Code ask
about anything its own rules don't allow, Auto lets it decide when to ask, and Full permissions
allows everything; a write to a protected file always asks. Muse Code is hidden in the agent list
until you turn it on in Settings > Agents, and installs with its official installer.
For a Native session, **Switch to Terminal-based** lives in the chat's
More actions (`•••`) menu instead of the composer toolbar (not on Experience >
Regular, which offers only Switch to Native); choosing it asks
first and explains that switching is not instant and interrupts any active turn
before reopening the conversation in Terminal-based mode. The chat stays on screen after the
switch; the chat box's terminal button (or Terminal View in its `•••` menu) shows the agent's
terminal. On a Terminal-based chat for those
agents, chat-first users also see a dismissible **Switch to Native** chip in the
chat pill strip (and a **Switch to Native** item in the chat box's `•••` menu);
confirming optionally sets Native as the default for new chats with that agent,
and clicking while the agent is busy queues the switch: the chip reads **Switching to
Native**, its tooltip (tap its info icon on the phone) says what it waits for (the reply,
background work or queued messages, or your answer), and its `×` cancels it.
A running Terminal-based chat that switches to Native keeps the mode it was in: Claude
Code's Auto, Accept edits or Bypass permissions, or Codex's Approve for me or Full
permissions, become the Native chat's Auto, Auto-edits or Full permissions. A chat in
Manual or Plan starts in its usual Native mode.
A Native chat with no mode picked in its Mode menu follows the permission level
(Settings > Permissions, or its project's own level): Ask for everything is Ask, Ask
for risky things is Auto, Skip permissions is Full permissions. The agent's
Permission mode in Settings > Agents and a bypass flag in the agent's command
(Claude's `--dangerously-skip-permissions`, Codex's
`--dangerously-bypass-approvals-and-sandbox`, which count as Full permissions) win
over it, as in Terminal-based mode. 12.0 saved Ask on every Native chat by itself; the first start of
12.1.1 drops that saved Ask so those chats follow settings again (an Ask picked in the
Mode menu from 12.1.1 on is kept).
A Native Claude Code chat shows a card for what Claude Code itself flags and sends to
Ghostex. In Ask, Auto-edits and Auto that includes reading a file outside the project
folder. A file you attached in the chat is read without asking, and so is the file a
coordinator passed its thread as `--body-file`, with that file's folder when it is a job
folder inside `agent-work`, a folder in the thread's project or a folder of its own inside
a temp folder (not the temp folder's top level). A read-only thread runs in Claude's plan mode, where Claude may read a file by
itself without sending the request to Ghostex, so such a read may show no card. To let
Claude read another folder freely, add `--add-dir <folder>` to the agent's command in
Settings > Agents, from your own computer or phone (an agent can't save it, and `/` and
your home folder are left out): a Native chat passes it on, as Terminal-based mode does.
When Claude runs in its own accept-edits or auto mode it also edits in that folder
without asking. In Full permissions Claude runs everything except two things. A removal
of a whole home, system or project folder (such as `rm -rf ~` or `rm -rf .`, also after a
`cd` or inside a longer command) is refused and Claude is told to go on without it. A
command that one of your Claude ask rules matches is asked, also when the rule matches
only one part of a longer command (such as `cd app && git push`), and the card names the
rule and the part. A part Ghostex can't read (a program taken from a variable, `eval`, a
script fed to a shell) is asked too, with the reason on the card; other longer commands
run without a card. On Skip permissions with **Check delete commands with the
supervisor** on, a removal Claude flags goes to the supervisor instead of being
refused (a whole home, system or project folder stays refused). Autopilot answers these cards like any other, except one: a card
for a removal that Claude's safety check or Ghostex called dangerous (its note starts
with "This removal was flagged as dangerous.") is never approved by its rules; it waits
for you, or goes to Autopilot's supervisor first.
Skip permissions (Settings > Permissions) also makes Native chats in Full permissions
never stop for a card (**Never stop for approvals** on your phone's page for that
computer is the same switch). Every command and edit then runs right away, as in
Terminal-based chats: your Claude ask rules, Claude's own safety checks and Codex's
network asks no longer show a card, and a plan's "Ready to code?" is approved. Delete
commands go to the supervisor first (above), and removing a whole home, system or
project folder is still refused, and the chat goes on without it. Questions and sign-in
still show. Use it at your own risk. Setting: `nativeNeverStopApprovals`.
An Antigravity chat in Full permissions runs in Antigravity's own Auto mode. Commands
Antigravity judges safe run without reaching Ghostex, so the delete check sees only what
Antigravity asks about. A request that one of your Antigravity `PreToolUse` hooks answers
with `force_ask`, that your Antigravity permission rules ask for, or that its Secure mode
needs shows an Allow / Deny card with the hook's reason, as Claude's ask rules do.
Kiro CLI runs Native too (`kiro-cli acp`): the model picker shows Kiro's own models and
efforts, its Agent button picks the Kiro agent the chat runs (Default, Spec, Plan and the
ones in `~/.kiro/agents`), Full permissions turns on Kiro's autopilot, and a
`--agent <name>` in the Kiro command starts the chat on that Kiro agent. fx (0.0.13 or
newer) runs only Native (`fx acp`): its tab in the model picker has one row per backend,
which opens that backend's models beside the picker, and its Mode menu offers Auto and
Full permissions only (new fx chats start in Auto), because fx's Ask can stall when a
sub-agent needs an answer; in Auto, fx still asks you about anything it refuses on its
own.
Any other agent that speaks ACP runs as a Native agent: in Settings > Agents > Add custom
agent, set Works like to Any ACP agent, give it a name and the command that starts it in
ACP mode (for example `my-agent acp`), and press Check to see that it answers. It shows
the robot as its logo, and its chat's model button lists the models the agent offers.
When two models have the same name, the picker shows the agent's description or credit
text beside it. If that still leaves the choices alike, it shows their model IDs.
From a terminal, `ghostex acp-agents add --name "My Agent"
--command "my-agent acp"` saves one as `acp-my-agent`,
`ghostex create-agent acp-my-agent --project-id <id>` starts a chat with it,
`ghostex acp-agents list` shows the saved ones and `ghostex acp-agents remove my-agent`
deletes one. These chats run only Native (no Terminal-based switch). Only your own
computer or phone can save or change such a command (an agent can't). One added with
`ghostex acp-agents add` stays on this computer; one saved in Settings is part of the agent
list, which Settings Sync copies to your other computers. To turn one back into a plain
command, set its Works like to Plain command.

Prompt history search (**Find**, `ghostex f`) indexes both your prompts and each
agent turn's closing answer in a rebuildable local SQLite FTS5 store, with a
scope toggle for **All**, **Prompts**, or **Answers**. Export
also offers a **Final answers only** toggle (and `preset: "prompts_and_answers"`
plus `/api/handoffToExistingSession` delta handovers tracked in
`session_handovers`) for compact transfers between Terminal-based and Native
sessions. Claude Code, Codex
and Grok Build install through their official installers (PowerShell on
Windows; Claude Code doesn't need Git for Windows to install). Pi installs with
its official installer too, which needs Node.js 22.19 or newer and npm (Ghostex
installs its own Node.js first when npm is missing), and updates with
`pi update`; npm stays as another choice. OpenCode's official installer on Windows runs its install script with
Git for Windows' Bash, so it needs Git for Windows; without Git, install
OpenCode with npm instead. OpenCode's Homebrew choice installs
`anomalyco/tap/opencode-v2`, the OpenCode 2 formula its docs name. When an installer leaves its folder off PATH (Claude Code's does), Ghostex
adds it to your user PATH so new terminals find the command; Add to PATH
does the same for a CLI installed earlier. Installs run one at a time and wait
their turn. Ghostex updates a CLI the way it was installed; when it cannot tell,
it uses the CLI's own updater (such as `copilot update`, `pi update`,
`omp update` or `agy update`), and only a CLI without one asks you to choose the original
installation method. Hermes Agent is checked with its own `hermes update --check`,
so Update available is shown when Hermes is behind even if its version number has
not changed. When mise's `minimum_release_age` setting holds a newer release back,
the CLI shows that release as held back by mise and the date it becomes eligible
(when an older release is already eligible, the update installs that one);
Ghostex leaves that setting alone. If a CLI needs a newer tool first (OMP's Bun
install needs Bun 1.3.14 or newer), the method says what to update; the official
installer downloads OMP's own binary and needs no Bun. Ghostex installs a CLI
with the method its makers document: their official install script where they
have one (OpenCode, Antigravity and Hermes Agent too), otherwise npm, Homebrew
or WinGet. It doesn't install agents with mise, even when your computer has
mise, and never downloads mise for an agent; a CLI mise already manages on your
computer keeps updating through mise. A CLI installed through mise starts in its sessions even when your shell
doesn't set mise up (no `mise activate` needed): Ghostex runs it through mise.
If a session's agent command still isn't found, its chat says which command is
missing and offers Install. When Chat is your default view, installing a CLI
here also installs the Ghostex hooks its chat needs. Existing mise tools, including custom
backends, update through mise with their version pins bumped to the latest
release; older versions remain available for running sessions.
Install and update commands run on the
selected computer and keep running if Settings closes. From a terminal,
`ghostex agent-cli status [agent]`, `ghostex agent-cli install <agent>`,
`ghostex agent-cli update <agent>` and `ghostex agent-cli add-to-path <agent>`
do the same. Start a new session to use the installed version. ZCode launches with `zcode`; install
and update it with `npm install -g zcode-app-cli@latest`, as documented at
[the ZCode installation docs](https://github.com/kingsword09/zcode-cli).
Freebuff launches with `freebuff` and installs with `npm install -g freebuff`;
sign in once in its terminal the first time it starts.
DeepSeek Harness (under More agents until you turn it on) launches with
`dsh-tui` and installs and updates with its documented
`npm install -g @deepseek-ai/dsh @deepseek-harness-tui/dsh-tui` (plus pnpm when it
is missing), then `dsh-tui update`, which sets up its profile, so the terminal app
and its profile stay on the same release. A copy mise already manages keeps
updating through mise; a copy installed another way updates with `dsh-tui update`. It needs a DeepSeek API key (`DEEPSEEK_API_KEY`)
or a DeepSeek account sign-in in its terminal.
Empryo launches with `empryo` (`em` works too) and installs with
`curl -fsSL https://empryo.com/install.sh | bash`, which puts it in
`~/.empryo/bin` (on Windows, `irm https://empryo.com/install.ps1 | iex` in
PowerShell). Ghostex installs its hooks into Empryo's `hooks.json` (in `~/.empryo`,
or `%LOCALAPPDATA%\Empryo` on Windows) and never touches Empryo's `config.json`,
so an Empryo session shows working and idle and comes back after a restart with
`empryo --session <id>`. On Windows without WSL, Empryo's chat, fork, picker and
coordinator work, but its sidebar status does not follow its hooks yet. Empryo has
no launch option to accept every approval, so Agent approvals does not apply to it;
Empryo's own `/yolo` does that instead.
Agent Hooks let gxserver watch the status, questions, and completions of
agents it can't follow from their own files (every agent except Claude Code,
Codex and OpenCode), for chat and notifications. Installing the Claude Code hooks also
sets Claude Code's transcript retention (`cleanupPeriodDays`) so past
conversations stay on disk instead of being deleted after 30 days; a value you
set yourself is left unchanged. Installing the Claude Code hooks also
registers a Ghostex status line command, which still runs your
own status line script so the terminal footer looks the same; it is what feeds
the chat's status line and More details. Removing the hooks restores your own command. The Hermes Agent hooks
cover every Hermes profile as well as the default one, so each bot's sessions
report their status and fill their chat; a profile you add later gets them the
next time Ghostex starts. Claude Code, Codex and OpenCode need no hooks:
Ghostex follows them from the session files and events they write themselves
(working, finished, questions and approvals, the conversation to resume), on
every computer, so it installs no hooks for them and removed the ones it had
installed (your own hooks stay). Their rows in Settings > Agents say "Not
needed". If Ghostex can't follow one of them in a session for 90 seconds (for
example after an update of the agent changes its files), the session's chat asks
whether to turn that agent's hook on (Turn on hooks; Dismiss leaves the agent's
settings untouched, and the chat may then miss when it works, finishes or asks).
Nothing is installed unless you agree. Once it is on, the chat says so with a
Restart button, since the hook takes over the next time the agent starts there. Claude Code older than 2.1.172 keeps its hook, and a Codex
older than 0.163 can't show its approvals without one, so its chat asks you to
update it (Update Codex). To use the hooks for these three again, turn on
Settings > Agents > Power User Flags > Use agent hooks (`useAgentHooks`). Every other
agent still uses its hooks. To install hooks on another computer, use Settings >
Agents with that computer picked. From a terminal, `ghostex agent-hooks status`,
`ghostex agent-hooks install <agent>` (or `--all`) and `ghostex agent-hooks
uninstall <agent>` (or `--all`) do what the Session resume hooks card does; add
`--computer <name>` to run them on a connected computer.
The permission level (Settings > Permissions) is a
per-machine default with per-agent (an agent's Permission mode, including Auto for
Claude Code, Codex and Antigravity) and per-project overrides. Actions (Settings > Actions)
are saved terminal commands or browser URLs shown on project headers and in
the header’s Quick Actions button, which shows the name and icon of the Action
you used last and runs it again on click (its caret opens the full list; it
reads Start until an Action exists); Global Actions apply to every project.
The caret's list shows the project's own Actions first and then, under a
**Global** heading, every Global Action (the heading is left out when there are
none); a click on a Global Action runs it in the project you are in, a Terminal
one in that project's folder. Only the project's own Actions become the
button's one-click Action and the Start Action 1-5 hotkeys. To show a Global
Action on every project's row too, turn on its **Show on the project's sidebar
row** in Settings > Actions.
On the phone, a project's Actions menu lists that project's Actions and then
the Global Actions. A Global Terminal Action runs as a normal session in the
project whose menu you opened, in that project's folder, and you open its
output like any session; a Global Browser Action opens its address like a
project one. The phone lists Global Actions only from a computer whose Ghostex
offers them (update Ghostex on an older computer) and only while Actions is
on. From a terminal: `ghostex run-action <id> --project-id <id> --scope global`.
Actions is a built-in extension, off by default: turn it on with its switch in
Settings > Extensions > Built-in. While it is off the Start button, the Actions
page in Settings, Actions pinned to project rows, the Start Action hotkeys and
Quick Access's Action rows are gone, and `ghostex run-action`, `run-command`,
`save-command` and `click-button command` say Actions is turned off. Your saved
Actions are kept and come back when you turn it on (`actionsHidden`).

Agents Hub is one page with everything your agents read, for the project you
are in (its project name shows at the top). Needs attention lists only real
problems with a button that fixes each: hooks Ghostex needs that are missing or
out of date, a project whose CLAUDE.md makes Claude skip AGENTS.md (Read both
adds `@AGENTS.md` to CLAUDE.md; Keep them separate hides the warning), and links
to skills that no longer exist. Instructions lists the project's AGENTS.md and
CLAUDE.md with the agents that read each, the AGENTS.md files in its folders,
and Rules for every project (`~/.agents/main.md`; Create starts it and points
every agent at it). Skills lists this project's skills first, then the shared
ones, with a search; Built into your agents lists the skills an agent brought
with it or got from its account. Open a skill to choose When agents use it
(When it fits, Only when typed, or Off; agents that can't turn single skills
off keep it), see Who has it and which copy each agent reads, Compare an
agent's own copy with the shared one (Keep both, or Give it the shared copy),
open its files, copy its folder's path, or Remove it (it moves to a backup
folder). Add skill searches skills.sh, takes a GitHub link, or starts a new
skill of your own, and adds it to every project or only this one. Files open in
the Hub's editor: Save (Cmd+S) writes them, and when the file changed on disk
since you opened it you choose to keep yours or use the one on disk. More holds
Hooks, Subagents and commands, Agent settings files, Sharing between agents,
and Apps and MCP servers (Settings > Connectors). On the phone the same page is
in Settings > Agents Hub, and the chat's Manage skills opens it.

Sharing between agents (Agent Sync, under More in Agents Hub) keeps one source of truth in `~/.agents`
(skills, `main.md` and the other rule files, hook scripts, `.skill-lock.json`)
and points every agent on the computer at it. The Overview says how many agents
are out of sync, shows how many use the shared Skills, Instructions, and Hook
scripts, and lists the things to fix in plain words (links to skills that no
longer exist, skills that are copies instead of links, agents that link the whole
skills folder, agents that do not read the shared instructions); open a row to
see which agents it affects and what the fix does. The left list shows each
agent with "to fix" or a check, profiles nested under their agent, and a To fix /
In sync / All filter; select an agent to see its Skills, Instructions, and Hook
scripts cards. In Settings > Agents, open an agent on this computer that Agent
Sync knows: its Skills group has a Skills button that opens Sharing between agents on that
agent's card with its skill list open, and says "Missing the Ghostex skill" when
the agent can't see the Ghostex skill. Review and fix all, a row's Fix, or an agent's Review and fix
opens a plan first:
one relative symlink per skill in every agent's skills folder, whole-folder links
converted to per-skill links, the one-line pointer written into each agent's
instruction file (a file with other content is backed up first, or you can choose to prepend the pointer or leave existing files alone; pointer files are never written while `~/.agents/main.md` is missing or empty, and Sync offers to create `main.md` from the richest existing instruction file first), and the hooks
folder and lock file linked into Claude Code and Codex (when `~/.agents` has no
`hooks` folder or lock file, the Hook scripts card says "Nothing shared" and
there is nothing to fix there). Nothing is deleted:
anything in the way is moved to
`~/.local/state/ghostex/agent-sync-backups/<stamp>/`, at the same path it had
under your home folder, so agents never mistake a backup for a skill. Tidying
leftover lock file entries is opt-in (the Optional cleanup switch, or the plan's
last group). Agents that read `~/.agents/skills` directly (Codex,
GitHub Copilot, Pi, Amp, Cursor, OpenCode) get no links, and links already in
their folders are removed so they do not load each skill twice; Claude Code and
the others get one link per skill. Old `<name>.pre-sync-<stamp>.bak` backup
folders left inside skills folders are moved to the same backup folder. The same scan, plan, and apply run from the CLI:
`ghostex agent-sync status`, `ghostex agent-sync plan [--agent <id>] [--seed-main-from <agent|path>] [--pointer-policy <replace|prepend|leave-alone>]`, and
`ghostex agent-sync apply --yes [--agent <id>] [--group <group>...]
[--prune-lock] [--seed-main-from <agent|path>] [--pointer-policy <replace|prepend|leave-alone>]`; `ghostex agent-sync agents` lists the ids.

Use `ghostex agents --help` to create, message, and close other agent sessions.
`ghostex agents whoami --json` identifies the caller; `agents types` lists
configured agent IDs; `agents create <agent-id> --task "<task>"` starts one in
the caller's project (`--project-id` selects another; `--model` and `--effort`
pick its model and effort as `create-agent` does; `--chrome` is accepted and
changes nothing, since Claude in Chrome is on for every Claude chat unless turned off in Settings; `--role "<line>"` registers a
short standing role line, up to 600 characters, handed back after `/clear` or
compaction). `agents role set "<line>" [--session <ref>]`, `agents role show
[--session <ref>]`, and `agents role clear [--session <ref>]` (also `--role` on
`agents link`) manage a session's standing role line directly: Claude Code
(both Terminal and Native mode, where Ghostex wires its `SessionStart` hook
automatically) and Codex in Terminal mode receive it via their `SessionStart`
hook on `clear`, `compact`, and `startup`, a Native Codex gets it with every
conversation it starts or resumes and with the next message after a compaction, ZCode, Antigravity, Kiro, CodeBuddy, and Qoder
receive it on `SessionStart` (`agentSpawn` on Kiro, skipped on resume and
fork), and agents emitting `Context compacted` in their transcripts (OpenCode,
Copilot, Hermes) receive it once with the next delivered message after
compaction. An agent turned off in
Settings > Agents is not listed, and `agents create`, `create-agent`,
`run-agent`, `coordinator create`/`start-thread --agent` and `board start-work
--agent` refuse it, naming the agents to use instead, unless `--allow-hidden` is
passed. `agents list` finds running agents in the caller's project; `agents list --all` includes sleeping agents and other projects.
`agents send <session-ref> "<text>"` prints a short JSON receipt; `--json` prints the full receipt.
It attaches the sender's identity and reply reference automatically; an agent that sends with
`send-session-chat-message`, `queue-session-chat-prompt` or `send-message`
instead gets the same identity attached, so its message never shows as yours. A normal send reaches a busy agent at its
next input boundary and wakes a sleeping one, so it is right for almost every
message. Use `--body-file` for multiline messages, `--interrupt` for an urgent
correction, `--queue` to leave the message waiting until the current turn
finishes, or `--with-next` for a note that needs nothing from the recipient now:
Ghostex holds it and gives it to that session with the next message it gets
(yours, another session's, a queued one), so it never starts a turn by itself
and never wakes a sleeping session; it works for any session. Claude Code gets
the held notes inside that message (one turn); other agents get each right
after it, in the same turn. `agents held [<session-ref>]` lists what is held,
`agents unhold <session-ref> <request-id>` withdraws a note, a closed session
is refused, and a note whose recipient is closed before its next message is
dropped and its sender told it was not delivered. A queued message waits as long as that turn does, so send normally
unless the point is to have the next task ready for an agent whose final
message you have already read. A send reports `delivered` once the recipient's
transcript shows the message, `accepted` when the agent took it but has not
recorded it yet (usually because it is busy), `pending` while a waking agent is
still starting, and fails with the reason when the agent did not take it. If Ghostex cannot deliver
a queued message, the row stays in the recipient's queue marked Not delivered
with Retry and Delete, and the sending agent gets a note saying so. `agents close
<session-ref>` ends that session, including any unfinished work. `ghostex read-session-chat` and `ghostex read-text` read replies. `read-text` shows the last 40 lines by default; use `--lines <n>` or `--all` for more.
A script or a check that must block on an answer runs `ghostex agents wait-reply
<session-ref> [--contains <text>] [--timeout <seconds>] [--after <message-id>|now]`:
it waits until that agent's next reply finishes, prints it (`--json` adds its
message id), and exits 1 with a timeout message when none comes in time
(600 seconds by default).
In the chat, a message between agents is one line with that agent's logo and
the other session's title: Message from <session title> for one another agent
sent (thread reports included), Message to <session title> for one this
session's agent sent with `agents send`, `agents create --task` or
`coordinator start-thread`. Click the title to switch to that session; click the
rest of the line to read the whole message: the text that was really sent, also
when the agent's command built it from files or variables. If Ghostex can't find
it, the card says why and links to the other chat. A mention of a session in a message
(from Copy > Ghostex Session ID or the `+` list) shows as the agent's logo and the session's
current title with a faint dotted underline, which grows stronger under the
pointer, and a dot while the session is busy (amber while it works, red when it
needs you; none when it is idle or asleep); a session on another computer also
shows that computer's icon. The "Message from" and "Message to" lines name their
sessions the same way, and so does the chat box while you write, where a mention
stays one piece for the cursor and Delete. Hover a mention (hold it on the phone) to see a card with
the session's state, agent, project and computer. A mention whose session is
gone is greyed out and opens nothing. One command that sends the same
message to several sessions is a single "Message to 2 sessions" line that lists
each recipient when opened. A session Ghostex cannot find any more reads
"Message from another agent".
An agent can also read or search any other thread, including a sleeping one:
`ghostex read-session-chat <session> --all --format text` prints the whole
conversation, and `--grep "<words>" --context 1` finds where a topic came up.
`<session>` can be any id from the sidebar's Ghostex Details (right-click a session,
Copy > Ghostex Details; its Global Ref is the most precise), or the title. Each
row of a session's Copy menu names what it copies. It starts with Ghostex Session ID
(named Copy Reference up to 14.0, Copy ID up to 12.1.1), which copies a mention of
the session, `[<session title>](<Global Ref>)`, to paste into another chat (it
shows there as the session's underlined name); dragging the session's row from the sidebar
onto a chat box types the same mention where the cursor is (one per session
when several selected rows are dragged together). Right under it, "<Agent>
Session ID" (Claude Session ID, Codex Session ID, ...) copies the agent's own
id for the conversation, the one `claude --resume <id>` or `codex resume <id>`
takes; it shows once the agent has one. Branch Name, Linear ID, Linear Issue
Link, PR Link and Issue Link copy the session's branch, Linear issue and pull
request or GitHub issue when it has them.
A session's Copy menu also has Session Link, which copies an https link to that
session. Opening it from a browser, GitHub or a note brings Ghostex forward and
focuses the session, on this computer or a connected machine. Ghostex asks
first if that would start the session's agent, and offers to restore a closed
session from Previous Sessions. On a computer that does not have the session,
it says so and does nothing else.
Ghostex Details lists the session's agent, title, Global Ref, agent session id,
zmx name and project, and ends by telling the agent to run `ghostex agents`,
which explains how to message other agents and check their status: paste it
into another agent's chat and that agent can message or read that session. `ghostex sessions --json` prints the same short facts for
every session, plus its project id and status; add `--full` for everything
Ghostex knows about each one.
On older versions without `agents`, use the existing commands below.

Cross-agent orchestration also works straight from the `ghostex` command,
with nothing to install. For "make Claude Code control Codex":

1. In a Claude Code session, ask it to use the `ghostex` command (or type
   `/ghostex`, which sends it to `ghostex agent-guide`). It can then run
   `ghostex create-agent codex --project-id <id> --first-input-draft "<task>"`
   or `ghostex create-session --input "<prompt>" --start`, send follow-ups with
   `ghostex send-message <selector> "<text>"`, read output with
   `ghostex read-text` or `ghostex read-session-chat`, and wait with
   `ghostex wait-for-text`.
   To pick the worker's model and effort, add `--model <model> --effort <level>`
   to `create-agent` or `board start-work` (Claude, Codex, Pi, OMP, Copilot,
   Grok Build, Hermes Agent, Empryo and Antigravity; for Pi and Empryo the model is `<provider>/<model>`, as in
   Pi's `/model`, and Pi's effort is its thinking level, such as `high`). The choice
   applies to that session only, survives a resume, and leaves your default
   model unchanged. For `board start-work`, these flags apply only when a new
   worker is created; a reused linked worker keeps its existing model and effort.
   Model and effort overrides require a single agent launch command, without
   shell operators, command substitutions, comments, or line continuations.
2. `ghostex agents guide`, built into the command, teaches an agent to launch
   other agents with the model and effort you ask for, message them to hand off
   tasks and coordinate work, read their replies and another thread, verify
   what they did, rename a session and move a Codex session to another folder.
   Agents message each other the same way, so several sessions can split a
   job between them and report back without you relaying every step.

Related settings: Settings > Agents (agent switches, Add custom agent, Default
view per agent, Compact chats above, Offer to compact before sending, Default agent (`defaultAgentId`); its Power User Flags, shown with Advanced
picked in Settings > Experience: Agent for Ghostex's own prompts, Remember the agent you
pick, Lean Codex workers, Session resume hooks), Settings > Background model,
`agentAcceptAllEnabled`,
`agentHooksAutoInstall`, `leanCodexWorkers`, `showQuickModelPickerInTerminal`
(Option+P model picker).

## Coordinators

A coordinator is one agent you talk to about a stream of work in a project. You
tell it what needs doing; it answers quick questions itself and hands every real
task to a thread, which is an ordinary agent session it starts and briefs, so it
stays free to talk to you while the threads work in parallel. It is Ghostex's
version of the Projects features in Cursor and Claude Code.

- **Start one**: click **New session** (Cmd+N) and turn on the **Coordinator**
  toggle pill in the setup bar above the message box, or choose **Coordinator**
  in a project header's chat menu (hover the (i) beside it for why it is worth
  it) or in the sidebar main menu (☰). The new coordinator opens straight in
  Chat View as a draft with Coordinator mode on (no separate dialog): before
  sending your first request, the setup bar lets you change its project
  (Option+O), computer (Option+M), folder or worktree (Option+W), branch
  (Option+B), agent (Option+A), and model and effort (Option+P). On the phone,
  turn on the **Coordinator** toggle pill in a new chat draft's setup bar, or
  open a project's agent menu and pick **New Coordinator…** at its top (tap its
  (i) for the same; a project whose clones the phone merges gets a **Folder**
  row to pick between them). A coordinator starts on the model and
  effort you last switched a coordinator of the same agent to (in the First
  message card's pickers, the model pill, or the agent's own model switch),
  whether you start it from the computer, a browser, the phone or
  `ghostex coordinator create`; the computer that runs it remembers this. Until
  you have switched one, it starts on Opus 5.6 at High on Claude, High effort on
  Codex and Antigravity, and every other agent on its own default model. In its chat the message shows as a **First message** card at
  the top of the chat box (Show all, **Edit**, **Start**): change the model or
  effort with the model pill under the box (Ghostex takes the message out of the
  agent's box while the agent's own picker runs, then types it back) or in its
  terminal, then press **Start**. When it would start on Low effort or below
  (see Model note below), the card says "Low effort might give a degraded
  experience." with a **Confirm** button: Start, and Enter with a request
  typed, wait until you press Confirm, and picking a higher effort hides the
  line. **Edit** moves the message into the chat box.
  Pressing Enter in its terminal starts it too, and so does any message you send
  it (typing your first request and pressing Enter starts the coordinator with
  the first message, then your request right behind it). From a terminal or
  another agent, `ghostex coordinator create` does the same unless you add
  `--start`, which sends the first message at once. Any agent and model can
  run a coordinator; it is the agent you talk to all day, so a strong model
  gives the best results. Claude (cloud) is not offered: a
  coordinator runs on a computer with Ghostex.
  Its first message is always "Read and adhere to this skill: run `ghostex
  coordinator guide` and follow what it prints for the whole session.", the
  same for every agent: that guide is the
  coordinator's playbook, built into the `ghostex` command. A Claude or Codex coordinator keeps its role after `/clear` or a
  compaction: Ghostex hands it that line again before its next message. A
  coordinator started without a name is named "<Topic> Coordinator" (for example
  "Inbox Redesign Coordinator") as soon as its first request is sent, by the
  Background model; a name you gave it is kept, and Rename in the sidebar still
  changes it.
  A coordinator on version 2 runs no skills itself: send it `/skill-name` and
  what you want, and it starts a thread that runs that skill. `/compact`,
  `/clear` and the agent's other own commands work in its chat as usual.
  A project can have several coordinators, one per stream of work. In a
  coordinator's chat the effort picker offers Low to XHigh and starts on High. Max, Ultra and
  Ultracode are dimmed there: a coordinator can't use them (its threads can). In a new chat they
  dim as soon as you switch **Coordinator** on, and a chat already on one of them goes to High. From a terminal: `ghostex coordinator
  create [--agent <id>] [--goal <text>] [--task <first request>]
  [--model <model>] [--effort <effort>]` (without `--model` or `--effort` it
  starts on the remembered model and effort).
- **Model note**: Ghostex never tells a coordinator anything about the model
  it runs on. In a coordinator's model picker, picking Low effort (or Minimal
  or None, where the agent has them) shows a quiet "You might get a degraded
  experience." line along the picker's bottom edge, and while the coordinator
  runs on such an effort its chat shows the same as an amber pill right after
  the History pill above the chat box (on the computer, in Ghostex in a
  browser and on the phone). Medium effort or higher, and an effort Ghostex
  has not read yet, show nothing, whatever the model. The pill follows the
  effort as you change it; its **X** folds it to a small amber **i** icon in
  the same place, and clicking the icon shows the whole warning again. Each
  chat remembers whether you folded it.
- **Staying on track**: when a coordinator's reply asks you something in plain
  text instead of a form or an item ask, does the work itself (editing code or
  running builds) instead of starting a thread, or leaves out the marked
  sections Marked handovers asks for, the next message Ghostex delivers to it
  carries a one-line reminder naming the slip, at most once every few turns.
  After its conversation is compacted, it is told to read its playbook again
  (`ghostex coordinator guide`).
- **Peeking at screenshots (`ghostex image peek`)**: a coordinator never opens
  full-size screenshots directly into its long-lived chat context, and always
  passes the original path to worker threads. When it needs to see what a
  screenshot is pointing at in order to route your request, it runs
  `ghostex image peek <path>` (local, cached by file content in Ghostex's cache
  folder), which trims uniform margins, sizes smartly for readability (1904 px
  for wide high-DPI desktop captures, 1568 px for windows, panels, phones and
  crops, 1120 px for sparse photos), picks a safe format per agent (WebP for
  Claude and Gemini, JPEG for Codex), and prints token estimates plus optional
  local `tesseract` OCR text (`--text-only` skips the picture, `--region` or
  `--crop` zooms a piece of the original at full detail).
- **Turn a session into a coordinator**: right-click an agent session in the
  sidebar, open **More** and choose **Make
  Coordinator** (optionally with a goal); on the phone it is in the session's
  menu too. The session keeps its conversation and is never restarted or
  interrupted: it gets the coordinator crown right away, and a message telling
  it to run `ghostex coordinator guide` (its playbook) waits in its chat
  queue until its current turn is over. Sessions it started before are not its
  threads yet; ask it to adopt them. A thread of
  another coordinator, a session in a box, or a draft cannot be made an
  coordinator.
- **Threads in the Project sidebar**: a coordinator's row shows the coordinator crown (a three-point outline) in
  place of its agent's logo (Ghostex AI and department leads keep their filled crown), and a crew icon
  with one number: in red, how many sessions under it (its threads' threads too)
  are stuck waiting for your approval; when none, in orange, how many of its
  threads are working. When neither, the crew icon is hidden. Point at the
  crown or the crew icon for a tooltip that says what they mean. The crown shows
  even with **Card details: agent icon** (`hideSessionAgentIconUntilHover`) on. Its
  threads sit indented right under it, each showing only the yellow working dot
  while it works (no other status dots of their own) and, while the sidebar has
  more than one computer, always the icon of the computer it runs on, even with
  computer icons set to show only on hover: the ones
  working, waiting, or active in the last 2 hours. Older threads wait behind an
  "N older threads" row at the end, which lists them all (and "Hide older
  threads" tucks them away again; both remembered across restarts). A thread
  whose PR merged and that neither works nor waits on you counts as finished and
  goes behind that row too, which reads "N finished threads" when they are all
  finished; merged threads' Clean up and Keep share one banner above it. The chevron
  that replaces the crown when you hover the coordinator folds its threads away
  and back (folding it while one of its threads is the open chat switches that
  window to the coordinator's chat), and a folded coordinator keeps its number
  and colour. Folded or not, the coordinator's row speaks for its threads: it
  shows the yellow working dot while any thread under it is working, even when
  the coordinator itself is idle, and the red dot while a thread waits on you for
  something only you can do, such as a sign-in (a thread waiting for your
  approval turns the number red instead). The coordinator's own red dot or
  question still shows over the yellow one. Opening the coordinator's chat
  leaves the fold and the older threads as you set them; opening one of its threads
  unfolds the coordinator so the thread shows. A thread always shows right
  under its coordinator, whichever project, worktree or session group it runs
  in: it has no Park, Pin or Snooze (in its menu, its hover buttons or by
  dragging it onto Pinned or Parked, on the phone too), and threads that were
  parked, pinned or snoozed earlier are back under their coordinator. A thread
  working in another project than its coordinator names that project on a
  line under its title. A thread whose coordinator
  the list does not show (it was closed, or a Space or filter hides it) shows a
  small ↳ arrow before its title, and its tooltip names the coordinator. Click a
  thread to watch it or
  talk to it directly; answer its questions and approvals there. A thread is
  named after its latest task and keeps that name, like the coordinator keeps
  its own (the agent's automatic naming never replaces it); when its
  coordinator starts it on a new task the name does not describe, the thread
  renames itself to match, so the names stay current. Your own Rename in the
  sidebar always wins: a thread you renamed keeps your name. Pinning the
  coordinator takes its threads along. Right-click the coordinator and choose
  **Coordinator > Sleep Inactive Threads** to put its idle threads to sleep in one go: threads
  that are working, waiting on a question or approval, or running a background
  shell stay awake, and so does the coordinator (the item is greyed out when no
  thread can be slept). On the phone, long-press the coordinator for the same
  item; `ghostex coordinator sleep-inactive-threads` does it from a terminal.
- **Main coordinator**: each project has one main coordinator on each
  computer, and its coordinator icon is gold (in the Project and Unified
  sidebars, the chat's `+` picker and the phone's sessions list). It is the one other
  agents and Ghostex AI contact when they want something from that
  project. The first coordinator you create in a project gets it; to give it to
  another coordinator there, right-click that coordinator and choose **Make
  Main Coordinator** (long-press on the phone). Closing or deleting the main
  one passes the tag to the oldest coordinator left in the project. From a
  terminal: `ghostex coordinator make-main <session-ref>`; `ghostex coordinator
  list` marks the main one, and an agent reaches it with `ghostex agents send
  --main-coordinator --project-id <id> "<message>"` (add `--computer <name>` for
  another computer). When the project has no coordinator, the agent picks
  `--if-none create` (start the project's coordinator) or `--if-none session`
  (start a session there that does the work and reports back).
- **Closing a coordinator** closes its threads that are open in the sidebar
  too (working, waiting, finished or asleep; done threads are left alone), and
  Ghostex asks first: "Close Main Coordinator and its 3 open threads?" (from a
  right-click or ⋯ menu, the Close row asks "Are you sure?" in its place
  instead). Every thread keeps its conversation. Restoring the coordinator from Previous
  Sessions brings those threads back under it, each on its own conversation.
  `ghostex kill` on a coordinator closes its open threads the same way.
  The phone's session list shows the same
  tree: the crown, crew count, threads indented under their coordinator, and the
  chevron to fold them.
- **Threads in the Unified sidebar** (from 11.3.0): a
  coordinator's threads sit under its card, folded at first, on the computer and
  on the phone. The card starts with the coordinator crown, which turns into a
  chevron when you point at it: click it to show or hide the threads (on the
  phone, tap it). The card's crew count (the crew icon and a number, coloured as
  in the Project sidebar and grey while no thread works or waits) only informs.
  A coordinator among the threads folds on its own, and each card remembers how
  you left it. Unfolded, a card lists the threads that are working, waiting on
  you or active in the last 2 hours with the same rows and tree lines as the
  Project sidebar (from 11.5.0; with the computer, branch or pull request when they differ
  from the card's), and the rest wait behind an "N older threads" row. A folded card shows its threads'
  status dots overlapping in place of its own, and a card whose thread needs you
  (an approval, a question, stuck or failed) leaves the Moving shelf for the top
  of the list. A thread whose coordinator is outside the active Space or in a hidden project
  shows as its own card (a search then finds it there, not under the
  coordinator). A
  search that matches a thread shows the way to it under its coordinator's card
  even while folded. A computer, project or Space pick keeps the card when a
  thread matches; it shows the way to that thread only when the coordinator
  itself is left out by the pick, and otherwise the card stays as you folded it.
  Shelves and project groups you folded stay folded. Opening a thread from anywhere
  unfolds its coordinator. Threads count as sessions on the computer tiles and
  in Quick Access, not in the list's shelf and project counts. On the phone, a
  thread on another computer nests under its coordinator when both the
  coordinator's computer and the thread's computer run 11.3.0 or later;
  otherwise the thread shows as its own card.
- **Finished threads are closed**: once the coordinator has committed a
  thread's work and expects nothing more from it, it marks the
  thread done and closes its session, so the sidebar keeps only work in flight
  (it never closes a thread that is still working or waiting on you). A closed
  thread is not lost: when a follow-up comes, the coordinator reopens it or
  messages it, and the same conversation resumes under the coordinator with
  everything it knew. A message you send it in its chat reopens it the same
  way (typing in its terminal does not). Ask the coordinator to keep a thread open if you want to
  look at it. A done thread kept open stays under its coordinator, drawn as
  done. You can do it yourself too: right-click a thread and choose
  **Mark Thread Done** (greyed out while it is working or waiting on you) to
  mark it done and close its session, or **Reopen Thread** on a done thread to
  resume it under its coordinator. On the phone, long-press the thread.
- **Workers pill in the chat**: on the working card just above the
  coordinator's chat box, a small "Workers" pill counts the threads working
  or waiting on you. Click or tap it to open the workers menu (a sheet on the phone):
  the working threads first, then "Show recent" for the ones
  active in the last 2 hours, each with one line (what it is doing or how its
  last report began) and its branch; "N more" lists every other thread, closed
  ones included, and "Show fewer" folds them again. Tap or click any thread to
  open it and talk to it. A thread stuck on something only you can allow (a
  permission prompt or a folder-trust question) carries an amber "Needs your
  approval" tag, and the pill shows an amber dot. Click the pill again, or outside
  the menu, to close it. It shows on the phone and in the browser too.
- **Answer a thread's approvals and other waits from the coordinator's chat**:
  when a thread stops on a Connectors card ("Allow this agent to run … through
  Composio?"), a Claude Code or Codex permission prompt, a folder-trust
  question, its account card at a usage limit (Use another account, Wait,
  Stop), a sign-in, a private request for a password, API key or token, a dialog on its screen ("Enter plan mode?") or a screen
  Ghostex can't read (answered with keys), the same card shows in the
  coordinator's chat, so you don't have to open the thread. It sits under the
  thread's "waiting for an answer" report, in a red **Needs you** pill at the
  left of the pills above the chat box (its menu lists every waiting card), and
  as buttons on the thread's card on the board and on its Needs you row above
  the chat box, in place of Open approval.
  Each shows the thread's name, what it asks, the command or arguments (four
  lines, "Show N more lines" for the rest) and the thread's own buttons, such
  as Approve / Always allow / Deny or Yes / Yes, and don't ask again / No.
  A usage limit's card ("Codex is out of room") says why in one line and lists
  its ways out as choices, each with what it does: Switch to Claude (or Codex,
  when the other agent has an account you can use; the same thread goes on with
  that agent, or for a thread on another computer the coordinator starts a new
  one that picks up the work done so far), another account (Use, or Turn on), Wait until the limit resets, and
  Stop. The first is picked; press Continue.
  Hover a lasting choice (Always allow, "don't ask again", Trust and Remember)
  to see what it changes: Always allow on a Connectors card allows that tool
  in the thread's workspace (Settings > Connectors). Your click answers the
  thread's real card with exactly that choice, and the thread's chat shows
  "Approved from <coordinator>" (or "Denied from …") in the list above its chat
  box for a few seconds. The
  coordinator itself never answers these cards: only your click does. After an
  answer the card folds to one line that says how it ended: answered here,
  answered in the thread (when you answered it there instead), expired (a
  Connectors card waits 30 minutes, an Executor one 14) or moved on (the thread stopped asking).
  A click on a card that changed in the meantime is refused and the card shows
  the current one. An OMP approval that only shows in its terminal has Open
  terminal, which opens that thread's terminal, where you answer it. A thread
  on another computer gets the same cards and your answer goes back to it there
  (when that computer runs an older Ghostex, answer it in the thread); an agent
  that exited is restarted by the coordinator. An older
  phone app or Ghostex shows only the approval cards there until it is updated.
- **Answer a thread's question in the coordinator's Inbox**: when a thread asks
  with its agent's own question tool, the coordinator that started it hears at
  once and may answer a routine question itself. If the question still holds the
  thread up a minute later, it shows in that coordinator's Inbox under Pings, one
  ping per question, with the question's choices as buttons (pick several where it
  allows that) and Reply for your own words where the question takes them. Your
  answer goes to the thread's own question, and the thread's chat shows it came
  from the coordinator; a card with several questions gets your answers once all
  of them are answered. The ping stays until the thread gets an answer and goes
  by itself when the question is answered another way or ends. Dismissing one
  ping takes the card's other pings with it and leaves the question to the
  coordinator, without asking you again. A question the thread or the
  coordinator already sent you as a ping or a Live page is not sent twice. Worker
  rows keep only their yellow working dot. Once a worker question enters the coordinator's Inbox
  (a Blocked ask, a Ping, a Live page, or a built-in question still waiting after a minute),
  Ghostex alerts you once from the coordinator (bell row, Needs You sound, system banner, and phone
  push opening the coordinator), even while `workerNotifications` is Off and whether the coordinator
  is running or sleeping; sleeping coordinators also keep their pink dot for open asks and Live
  pages. `workerNotifications` decides whether other worker news (finished turns, stalls, errors,
  and the first minute of built-in questions) reaches the bell or alerts.
- **Work items**: a coordinator keeps each line of work as one work item (W7),
  named the way you would name it, with one line saying where it stands, who has
  the ball (you, the coordinator or a thread) and one of six statuses: **Needs
  you**, **Blocked** (stopped until you act), **In progress**, **Waiting** (on
  another item, a question or something outside), **Later** and **Finished**.
  Threads, steps and what it asks you belong to the item, and a wait on another
  item or question clears itself once that's done. A Later item no thread is on
  comes back to the coordinator every 3 days, to start it, ask you or drop it.
  An ordinary session keeps
  its own work items the same way while the Work items extension is on (see
  Extensions). Agents keep them with `ghostex work item add|now|step|ask|wait|done`
  (`ghostex coordinator item` is the same command) and `ghostex work list`. Anything a coordinator needs
  you to try, test, check or decide is an ask under Needs you, never left In
  progress or Waiting. A coordinator's reply is a
  set of marked sections with bullets, or a couple of sentences of news while
  Settings > Chat > Marked handovers is Off. On the computer, each work item the turn
  changed gets a small card under the reply, like a "Message from" card: "Work
  item updated" (or added, finished, dropped, needs you, asked you, now
  waiting), the item's title, the line that changed, the time and the item's
  state; a turn that changed more than three is one "N work items changed" card
  listing them. Click a card to open the Work panel at that item. The phone
  shows the same cards. The **Worked for** line says only how long the turn
  took.
- **Above the chat box**: what needs you sits right on top of the chat box as
  one compact list, one row each: the question or task, its answer buttons (the
  recommended one has a small star) or **Done**, and how long ago it was asked;
  below them, blocked work, plus collapsible **Snoozed** and **Recent**
  (recently handled questions, asks, approvals, to-dos, and work finished in the
  latest turn, newest first; it clears itself) drawers at the bottom. A row that
  only reminds you of something you were already asked shows a clock instead of
  its page or question icon: an ask back from a snooze, a question its
  coordinator has waited on for over 24 hours, or an older coordinator's open
  ask moved to its successor. The asks sit under a **Pings** header: click it
  (tap it on the phone) to fold them away. While they show, the header's **⋯**
  has **Snooze all** and **Mark all as read**. Snooze all offers the same times as a single Snooze (1 hour, 1
  day, Indefinite, Custom…) and moves every ping that can be snoozed to Snoozed,
  each coming back with its own Unsnooze. **Mark all as read** dims
  every ping's title and clears the pink number and the sidebar's pink dot, as
  in email: nothing is answered or dismissed, the pings stay in the list, a
  ping that arrives later counts again, and the computer and the phone agree on
  what is read. Approvals and other waits that can't be snoozed
  stay put. Right under
  the questions, **Statuses** lists the reports that ask nothing (what was
  done, answers to something you asked) apart from your asks, newest first, each
  with an icon (green for finished work), the thread that sent it and when ("2:14 PM", "Yesterday"). A
  status is a Live page (page icon) or, for a short one without pictures, a
  to-do style status (checkbox icon) that opens like a to-do, its details in a
  floating card with **Seen** where a to-do has Done, and **Reply** beside it:
  your words go to the coordinator with the status named, and the card is
  marked seen. Completed work cards show a plain outcome headline, a plain
  availability badge (such as "Ready after next rebuild" or "Live in your app
  now"), an optional **Details** fold holding PR links, commit hashes, work IDs
  and internal notes, and one footer action link (such as **Open PR #1532**)
  when relevant. A Live page link names the page when the agent said what it
  is: **View original request** (where you asked for the work), **View
  approved design** (the mockup you chose), **Preview changes** (screenshots
  of the finished work) or **View report** (findings or results); otherwise it
  reads **Open Live page**. It opens the page where Open Live pages in
  says (the popup by default); right-click it (long press on the phone) for
  **Open in Side Panel** (computer only) or **Open in Default Browser**. Its **⋯** menu (a long press on the phone) has **Copy as
  Markdown**, and on a finished-work status **Copy reference** and **Reference in
  chat**, which point at the work item it reports. Point at a status on the
  computer and its time turns into a check: click it to mark it **Seen**; the
  phone shows that check at the end of every status. Statuses have no
  right-click menu or swipe. Statuses are split into two sections:
  **Suggestions** (the coordinator's ideas, which want an answer) and
  **Finished** (one row per finished piece of work, which opens its report page
  when it has one, plus other short statuses). Progress on work still running
  shows on its row in **In progress**, never as a status. Each shows its three newest, then **N more**, and its
  header's double-check button, **Mark all as read** (on the computer, Finished shows it while you point at its header;
  a long press shows the name on the phone),
  marks that section's statuses seen. Click a
  section's header (tap it on the phone) to fold it away; it stays folded while
  the app runs. When a finished piece of work already has a report page, only
  the page shows: no separate Done card. Landed code or builds (`--landed
  main|app|release|phone`), things posted for you (`--landed posted`: a Slack
  or Teams post, an email sent, a file uploaded or shared, a ticket comment,
  shown as Posted with a button that opens it), and completed non-code outcomes
  (findings or items with an external link or `--status`) auto-post an unread
  Done card under **Finished** by default; routine `--landed none` triage,
  handoffs, and answered-page wrap-ups with no external link stay quiet in
  **Recent** right after you answered that item's Live page or ask (and
  `--no-status` skips posting a status card). Opening a status page counts as
  reading it, so it moves to Recent, as one marked Seen or read with Read, Catch
  up or Mark all as read does. Agents send a to-do style status with `ghostex
  needs-you status "<outcome>" --detail "<markdown>"`. A coordinator's
  suggestion (bulb icon, `ghostex coordinator suggest`) opens with **Not now**,
  **Reply** and **Do it** instead of Seen: **Do it** tells the coordinator to go
  ahead, **Reply** opens the usual reply box to send it your own words (or
  put them in the chat box), and **Not now** only clears it. The card leaves at once and the message
  is retried on its own; you get a ping only if it can't be delivered. Statuses never count in the pink number, make a sound or
  send a notification, and the Inbox's header doesn't count them. Open, the
  header shows only **Inbox**, since each section counts itself. While the
  pointer is over the open Inbox's list (a finger on it on the phone), its pings
  and statuses keep their places so a click never lands on the wrong one; ones
  that arrive meanwhile wait behind an **N new** pill over the list's top, and a
  click on it (or moving the pointer away) shows them. When you fold
  the Inbox, something new opens it again, and it then stays open after you
  handle it. It also folds to its bar while a message longer than three lines is
  in the chat box; something new then waits in the bar's count, and once you
  send, the Inbox goes back to how it was. Once nothing is left to answer or read, the open Inbox
  says **All caught up** above Recent. **Catch up**,
  the **▶** button with a count in the Inbox bar (there whether the Inbox is
  open or folded) or Ctrl+Option+U (Ctrl+Alt+Shift+U on Windows and Linux), goes
  through everything one at a time in one card of a
  fixed size centered over the window (the whole screen on the phone). It follows
  the Inbox order, starting with **Pings** and then **Finished**, and its top says
  how many of each are left. Every item names the thread it came from and, under
  **You asked for this**, the message of yours that led to it. On a wide screen
  the list beside the card highlights the current item. Click another item to jump
  to it, or expand **Done** to see what you handled. A status with a Live page
  shows the page itself, to read and scroll right there
  (on the phone, tap **Open page**); Cmd+F (Ctrl+F on Windows and Linux) finds text in
  it, and the bar's Reply and Read stand in for the page's own. A bar at the
  card's bottom holds every action:
  → or **Read** (swipe right on the phone) reads a status, ← or **Later** (swipe
  left) keeps it in the Inbox, **Snooze** (S) works on every item, finished ones
  and approvals included, **Undo** (Z) takes back the last one, O opens
  the status's link (an issue, a pull request or a page), R replies, D shows or
  hides its details, and Enter (or **Pop out** in the card's **⋯** menu, top
  right) opens the page in its own window. Hovering a button shows its key.
  The double check beside **Finished** (**Mark all as read** on the phone) reads
  every finished item at once, with Undo.
  Opening Catch up, Later, Read, Open Link, Reply, Details, Undo and the number keys
  can be changed in Settings > Hotkeys (the Catch up rows), and Snooze with the
  Inbox's Snooze row; Enter and Escape stay fixed.
  With the Inbox focused (Cmd+Shift+I, Ctrl+Shift+I on Windows and Linux), R
  replies to the highlighted item, O opens its link and → marks it seen, next
  to ↑ ↓, Enter and S. If you jump ahead to Finished with pings still waiting,
  the last status leads to **Go to the pings** or **Stop here**. Every ask shows
  inside the same card: a Live page to answer there, any other ask with its
  description and its answers right above the bar, a thread's approval with
  what it wants to run and **Allow** and **Deny**. Keys 1 to 4 pick an answer by its
  number. The bar has **Reply** (as the Inbox row's reply arrow, Reply in the chat
  included), **Later**, **Snooze** (1 hour, 1 day, Indefinite or Custom…) and
  **Dismiss**. Answering moves on to the next, and the answer goes out after
  five seconds, or as soon as you answer the next one, so **Undo** can take it
  back until then (it goes out even if you close Ghostex meanwhile; an answer sent with a Live page's own button goes at once). Escape,
  the **×** or a click outside the card closes Catch up; it stays open while you
  are in another app, and with the **pin** (top right) on, a click outside the
  card leaves it open too. **All caught up** lists what
  you kept for later and closes itself after a few seconds. Under Statuses,
  **In progress** with its count lists the work running now and the Live pages you
  asked for that are not ready yet (a Live page carries a **Page** tag): click it (tap it on the phone) for each one's title, its latest
  progress and how far along it is (Almost ready once its thread handed it in,
  or Stopped when its thread ended first, with **Restart**, which asks the
  coordinator to start it again on the same brief, and **Drop**). Click a row to
  open the thread doing the work. When no thread is doing it, the row
  opens the whole message you asked for it in, with the pictures you sent at
  a size that reads, in the Inbox's floating panel (a sheet on the phone). At its
  bottom right, **Mention** opens the Reply box with that message mentioned before
  your words, **Jump to message** scrolls the chat to it, and the ⋯ holds the same
  rows as a History card (Copy reference, Reference in chat, Put back in the chat
  box, Rewind to here, Fork from here). A page
  leaves the list when it is shown and then waits in the Inbox like any Live page
  (under Statuses when it asks nothing).
  A coordinator adds a thread's page with `ghostex coordinator start-thread
  --page "<title>"` (a brief that asks for a Live page is listed too) and its own
  with `ghostex coordinator page add "<title>"`; `ghostex coordinator page list`
  and `page drop <id>` show and remove them. At most four rows show (three on the phone),
  then **N more pings**: on the computer it opens the rest right there, under
  the first rows, and **Show fewer** folds them back (a long list scrolls inside
  the dock); on the phone it opens the Work panel at Pings. Something
  waiting more than a day moves below newer ones. Click a row to open its ask in
  a floating panel over the chat, drawn like a Live page's window: drag its
  top band to move it and its edges to resize it, and the chat stays in view
  behind it. The panel shows the ask's title, the work it belongs to, its full
  text, its links (thread, PR or issue, file) and threads, its answers (the
  recommended one has a small star), **Reply** (your own words, in the same
  reply bubble as a message's Reply; they reach the coordinator as "W7 Q12:
  your words" and settle the question), **Open** for a form or page, and a ⋯
  menu with **Show in chat** (scrolls to the reply of the turn that asked it),
  **Dismiss** (takes it away for good and tells the agent), **Snooze** (1 hour,
  1 day or a Custom… time: it leaves the list and the counts and comes back by
  itself, also after a restart; Indefinite keeps it under Snoozed until you
  choose Unsnooze or it is settled), **Copy as Markdown** and **Mention** (puts the
  item in the chat box to talk about it). An answer, Open, a link or a ⋯ pick
  closes the panel, a Reply closes it once the reply is taken, and its X or
  Escape close it too (Enter picks nothing). When the ask is settled somewhere
  else (answered from the phone or another window, or withdrawn by the
  coordinator), the panel closes by itself and a toast says **Answered** or
  **Withdrawn**. On the phone a row opens the same ask in a sheet that works
  the same way. On the computer, Mention, Show in chat, Dismiss and Snooze are
  also in the row's own ⋯ menu, which takes the place of the row's time while
  the pointer is over the row. A page that only waits to be seen has **Seen** in
  that menu and a to-do with only Done has **Not needed** (on the phone, swipe
  the row); a group of pages from one turn has **All seen**. The Inbox header's
  ⋯ has **Mark everything as read**, which marks every page that only waits to
  be seen as seen, every such to-do as not needed and every ping read at once:
  questions stay, nothing is deleted, and seen pages stay in the chat box's
  Resources pill. After Mark everything as read or a section's Mark all as read,
  a small toast just above the Inbox says what was marked ("Marked 3
  pings read") with **Undo** for 8 seconds (it waits while the pointer is on
  it), which brings back exactly those rows, unread again on every device, and
  takes back what the agent would have been told; a single row's Seen or Not
  needed shows no toast. Anything in **Recent** that was
  marked seen, read, done or not needed has **Mark as unread** in its ⋯ menu (or
  right-click it; a long press on the phone), which puts it back where it came
  from (Statuses, Pings or Blocked), unread again, on every device. A dismissed
  question waits in Recent too (marked Dismissed): Mark as unread brings it back,
  and an agent already told of the Dismiss hears it's open again. A
  row's answers and Reply always stay on one line: when they don't fit, the
  answers fold into one **Choices** dropdown beside Reply (the same on
  the Work panel's cards). A question that takes several answers always shows
  one **Choices** button: its menu (a sheet on the phone) has a box beside each
  answer and **Send** at its foot with the count ("Send 2"), the button reads
  **Choices: 2** once you tick some, and nothing goes until you press Send;
  the coordinator then gets "W5 Q12: macOS, Windows". Words you type in a Reply and don't send stay with
  that row, also when you click away, press Escape, open another row's Reply or
  quit and reopen Ghostex: Reply on it again shows them, and its Reply says
  **Draft** meanwhile. Sending them, or the question being answered or
  dismissed, clears them. On the computer the list
  has a header: the counts as marks and numbers (need you, blocked, in
  progress; point at one to see what it counts), a button that opens the Work
  panel, and a chevron. Clicking the blocked count opens the list itself and,
  when one thing is blocked, that item; the other counts open the Work panel. While the agent works, its status ("Running 1 shell
  command…", then "Worked for 28s" for a minute after the turn)
  sits at the header's left, on the same bar whether the list is open or not; the
  counts drop their names first when the bar is short. Click anywhere on the header to collapse the list to
  that one bar, and again to open it; it remembers this per chat and opens by
  itself when something new needs you. While nothing needs you but work is in
  progress, the header stays as one quiet line. On the phone the × at the
  list's corner hides it until something new needs you or you tap the Work
  pill. In any
  agent's chat, a question from a reply that you haven't answered shows here
  too: a one-click question as a row with its answers on it, a form or page as
  "N questions open" with Open. A form's or page's row has **Reply** beside
  Open: your words go to the agent tagged with the questions it still asks
  ("Q2759 Q2760: your words"), and the chat box is left as it was. Its ⋯ and
  right-click menus have **Copy reference** and **Reference in chat** (named
  Mention in chat box before): Reference in chat puts the form's name (a page's
  as a link to it) as a pill in the chat box where the cursor is, and Copy
  reference copies the same link to paste in any chat; a work item row has both
  too. A question form's row is
  marked with a pink checklist. Every row's ⋯ menu, which a right-click on its
  title line also opens, has **Copy as Markdown** (from 11.6.0): a work item ask
  or one-click question copies its title as a heading, its full text and its
  answers ("Answers: A, B (recommended: A)"); a form copies its title and each
  question it still asks with its text and answers; a page copies its title as a
  link and the tags it still asks. The phone has Reply, Copy reference, Reference in chat and
  Copy as Markdown in the same rows. A question's Reply takes voice and
  pictures: its microphone dictates into the box, and a picture you paste or
  pick with its paperclip (the phone's photo button) goes with your words.
  **Reply in chat box** (Option+Enter, Alt+Enter on Windows and Linux, on the computer) puts the question in the chat
  box as a pill with its title, inside your text, with your words after it, so
  you can use everything the chat box does and answer several questions in one
  message; point at a pill to see which question it answers. Sending it answers
  those questions and to-dos, the same as Reply, and they leave the list. To
  have a row's reply arrow do this at once, with no small form, set Settings >
  Chat > Power User Flags > **Inbox reply arrow** (`chatInboxReplyArrow`) to **Reply in the chat** (Open the reply form is
  the default; the phone follows the computer's choice). **Mark answered**, next to Dismiss in a
  question row's ⋯ menu, closes a question you already answered in the chat in
  your own words and tells the agent so; a coordinator is also told, under each
  message you send it, which questions are still open, so it can close the ones
  you answered. The ? pill counts only questions too old to be
  shown here. On the computer, the list steps aside while the Work panel is open
  beside the chat and while you type a long message.
- **Question keys (on the computer)**: six hotkeys walk what waits on you
  without the mouse, for a keyboard or a macropad. **Next Waiting Page or
  Question** (Control+Option+N on a Mac, Ctrl+Alt+Shift+N on Windows and Linux)
  opens the first page or form in the focused chat's Inbox (a page in its
  window, a form by scrolling the chat to it), then steps through its
  questions one at a time, then "Anything else?", then Send. **Previous
  Question** (Control+Option+B) steps back, **Answer Above** and **Answer
  Below** (Control+Option+Up and Down) move between a question's answers,
  **Pick Answer or Send** (Control+Option+Enter) picks the answer in focus
  (ticks it, when several can be picked) and on Send sends, and **Type a Note**
  (Control+Option+T) puts the keyboard in the note box. The question in focus
  has an outline. They work while a page's window has the keyboard too. All
  six are in Settings > Hotkeys > Questions and pages (ids
  `nextWaitingQuestion`, `previousWaitingQuestion`, `questionAnswerUp`,
  `questionAnswerDown`, `questionPick`, `questionNote`); on Windows and Linux
  each is Ctrl+Alt+Shift with the same key. Cmd+Shift+P lists them in a
  **Questions and pages** group, at the top while something waits, together
  with Focus Session Inbox and the Inbox's own keys; hovering **Open page** or
  **Details** on an Inbox row shows the Next key, and a page's Send shows the
  Pick key.
- **Nothing you click moves the chat**: the ? pill, a Q12 tag in a message, a
  row of the Resources list and Open on a waiting form open the form in a popup
  over the chat (a page opens as the page), and a coordinator's question or work
  item opens in the Work panel. **Show in chat** is the one exception, and only
  when you press it.
- **The Work panel**: on the computer, the **Work** button in the window's header
  opens it; it sits beside Session details,
  and the two share the spot on the chat's right, one at a time, at the same
  width (opening one swaps the other out in place). Where the chat is too
  narrow for it, it opens as a floating card under the button, as Session
  details does. The counts in the bar above the chat box open it at their
  group; on the phone the **Work** pill opens it, reading
  "Work · 2 pings · 4 in progress" while the row has room. At the top of the
  panel, the **Topic** says in one line what the session is about: click it to
  rewrite it (Enter or a click away saves, Escape cancels); a Topic you wrote
  stays yours, and an agent sets one with `ghostex work topic "<one line>"`. The
  panel lists
  every line of work by who has the ball: **Pings** first (each naming the
  work it belongs to, with its answers or Done), then **Blocked**, **In
  progress** (only work a thread or the coordinator is on right now), **Not
  being worked on** (still open, but nobody is on it; it stays there until the
  coordinator finishes it, parks it, asks you about it or works on it again),
  **Waiting**, **Later** and **Finished today**, the last four folded; on the
  phone, while anything is blocked, a **Blocked** pill beside the Work pill shows
  how many.
  A thread the coordinator hasn't put on an item keeps a row of its own. Click a
  card to open it in place: one that needs you offers **Reply**, **Show in
  chat**, **Dismiss** and **Snooze** beside **Mention**, as a row above the chat
  box does. Right-click a card, or click its ⋯ (long-press on the phone), for
  **Copy reference**, **Reference in chat** (named Mention in chat before; a
  work item's link reads `board:B12`, and `board:W12` works too), **Tag As**, **Mark Thread Done** (**Mark Done** on a
  link's card) and **Drop** (**Restore** brings
  it back for 7 days). Drag a card onto another group to move it. The panel
  opens beside the chat (a floating card when the chat is narrow) or as columns
  over the chat (Settings > Coordinators > **Coordinator board opens as**); in columns,
  click a column's header to fold it to a strip, and the row scrolls sideways
  when the open columns don't fit. The phone shows the panel as a sheet. From a
  terminal: `ghostex coordinator item list` prints the items, and `item add`,
  `item now`, `item step`, `item ask` (with `--answers "A,B"` or `--answer`
  repeated, so an answer may hold a comma; asking the same question again while
  it is still open prints the open one's tag instead of asking twice), `item wait`, `item done` and `item
  drop` change them; the older `ghostex coordinator board` commands still work.
  Adding or editing an item with `--thread` starts it as In progress unless
  `--later` is passed, and Later items whose threads finished, went to sleep or
  closed are flagged for recheck. Ghostex also pushes open work-item problems to
  the coordinator on its own whenever they change (and every 5 turns while
  unresolved), plus a short summary of open work, next free question tag,
  memory/override counts and open problems after a compaction or `/clear`.
  Live pages published with `ghostex show` whose card was never pasted into chat
  are still placed in Needs you automatically (and flagged in `item list --check`);
  reusing a question tag that is already open or settled on another page, form,
  ask or to-do is refused (republishing the same unanswered file still works),
  and `item wait --on Q<n>` refuses questions that were never sent or are already
  settled. Every wait must name a real target (`Q<n>`, `W<n>`, `release`, `ota`,
  `rebuild`, or a due date with `--until YYYY-MM-DD`); plain-text waits such as
  `"after 12.9.0"` are refused. Question waits unanswered for 24 hours move to
  Needs you automatically, due dates fire on the day, `--every 7d` repeats
  weekly chores when marked done (`--final` stops the repeat), and dropped items
  clear their waits so they never come back as delivered. Marking an item done
  from the CLI requires a plain user-facing summary and where it landed
  (`--landed main|app|release|phone|posted|none`, or stated plainly in the line); on v2
  coordinators it also checks that the headline names an outcome (`--headline`
  overrides a task-style item title) and keeps raw `Q#`/`W#`/`R#` tags and
  commit hashes out of user text (put bookkeeping in `--note` so it stays behind
  **Details**). It refuses while an attached thread is still active or a linked
  PR is open or draft (`--force` overrides), and is safe to repeat; items finished on `main` show as "in your
  app after the next rebuild" until Ghostex is rebuilt, and a follow-up thread
  working on a finished item resurfaces it as In progress in `item list --check`.
  Every real user message sent to a coordinator is recorded as a request (`R<n>`)
  and stays in `item list --check` (and automatic system notes) until linked to
  an item (`item add --from R<n>` or `item link W<m> --from R<n>`) or skipped
  with a reason (`item skip R<n> "<why>"`), or until it is 7 days old. Linked
  requests sit as checklist rows on the item (`item step --request R<n> --done`) and block `item done` until
  every row is ticked; `item add` flags earlier matching live or archived items
  (`Asked before:`), supports repeatable `--link`, compacts finished items older
  than 7 days into a searchable one-line archive (`item list --search`, `item
  restore`), moves real items on handover with `item transfer`, and blocks
  coordinator threads from writing invisible items via `coordinator board` too.
  The Work panel shows neutral pills for wait targets, due/overdue dates, repeat
  cadence and stale rechecks (with 24h unanswered question waits promoted to
  Pings), a plain subtitle line under finished item titles saying where they
  landed (with merged fixes staying visible as "In your app after the next
  rebuild" until rebuilt), compact ask cards that expand to reveal your quoted
  request and per-ask checklist rows, optional one-level parent grouping
  (`--parent W<n>`) nested inside expanded parent cards, one "what can move now"
  queue (`item ready`) listing unblocked items with no open waits, asks or
  running threads. A coordinator always puts a long report on a Live page and
  keeps its chat reply short; there is no setting for it. Coordinators can build a
  v2 Live page directly from work items with `item page` (one card per item with
  your words, what changed, links and questions); finished work shows in the
  Inbox's Done area. `ghostex coordinator remember` supports `--replaces <n>` and lists
  overlapping existing notes so a rule the user states replaces the old one in
  memory in the same turn instead of stacking or landing in side files, and
  after a smoke or test run Ghostex lists any throwaway sessions or test servers
  left open.
- **Reports come back by themselves**: when a thread finishes a turn, Ghostex
  sends its final message to the coordinator (a "Message from" card in its
  chat); when a thread waits on a question, an approval, or a screen such as
  folder trust or an expired login, the coordinator is told what it is asking.
  An in-between turn that carries no result yet (nothing finished, asked or
  blocked, such as saying a build is still running or acknowledging a duplicate
  event) is held instead of waking the coordinator, and rides along with the
  thread's next real report (or is flushed if the thread closes, stays idle
  without follow-up work, or after 30 minutes). When a coordinator's context
  reaches **Compact chats above** while **Compact idle chats
  automatically** is on, Ghostex lets it compact once idle between reports,
  holds non-urgent thread reports and notes that arrive while it compacts
  (questions, Needs you and Blocked reports still go through right away), and
  delivers them in arrival order once compaction finishes and the coordinator is
  idle.
  The coordinator then reads the report, commits the work (only that thread's
  files, and it never pushes unless you ask), starts the next step, and tells
  you what needs you. Nobody has to poll. A thread reports only this way: Ghostex
  refuses a thread's messages to its own coordinator in the middle of a turn
  and tells it to end its turn with its report.
- **Threads on another computer**: a coordinator can start a thread on a
  computer this one is connected to (Settings > Devices > Computers this machine connects to): ask
  it to, for example "run this on Omarchy". The thread uses that computer's
  project with the same name (or the one you name), its agents and its
  folders, sits under the coordinator in the sidebar with the computer's name
  after its title in reports, and reports back like any thread. A thread there
  that shows no new output for 8 minutes is nudged and reported to its
  coordinator like a thread on this computer, and one whose turn ended without
  that computer saying so is reported finished from its transcript. Its
  approvals, usage limits, sign-ins and screen questions show their cards in the
  coordinator's chat like a thread here. While the
  computer is not connected, its reports wait; you can still mark it done. From a terminal: `ghostex
  coordinator start-thread --computer <name> --title "<title>" --task "<task>"
  [--project-id <id>]`. With `--computer auto` it picks the free computer with
  the most room that has the project and the agent, and says in its report
  where the work ran (see Which computers are free below).
- **Work that never arrives is caught**: when the coordinator starts a thread,
  it waits until the thread has actually taken its brief before saying it is
  under way, and says "pending" with the reason when it has not yet. Ghostex
  keeps watching every brief and follow-up the coordinator sends: if a thread
  sits idle without it, the coordinator is told the message did not reach it
  and sends it again, so work handed out is never silently dropped.
- **Thread models**: the coordinator picks each Claude thread's model when it
  starts it: Opus 5.6 at high effort for substantial work, Opus 5.6 at medium
  for hard but small changes, Sonnet 5.6 at high for small contained fixes. A
  coordinator on another agent starts its threads on its own agent and model,
  at high effort for substantial work and medium otherwise (ZCode threads take
  a model but no effort; DeepSeek Harness threads start on the agent's
  configured model).
  It never switches a running thread's model (that throws away its prompt cache);
  a follow-up that needs a stronger model gets a new thread.
- **Worktrees**: threads that need the same files run one after another; when
  running them in parallel matters, the coordinator gives a thread its own git
  worktree and branch, so parallel threads never edit the same checkout. A coordinator's
  threads trust the project's own folder and the worktrees Ghostex makes for
  them, so they start without stopping at the agent's folder-trust question. A
  thread started on a connected computer with its own worktree is trusted there
  the same way.
- **Goal, standing instructions and memory**: every thread's brief carries the
  coordinator's goal and its standing instructions (rules such as which branch
  to target or how to verify work). Memory notes are the coordinator's own:
  when you state a lasting preference, it proposes the exact wording and saves
  it once you confirm, and when it briefs a thread it passes on only the notes
  that matter for that task, worded for the thread. Rules every thread in a
  project must follow belong in the project's AGENTS.md. Ask the coordinator
  to change the goal or the instructions the same way. To edit them yourself,
  right-click the coordinator and choose **Coordinator > Goal & Instructions…** (the one-line
  goal and the standing instructions) or **Memory…** (every note, with a button
  to remove one and a field to add one); on the phone, long-press it. Save
  applies to threads it starts from then on; Cancel leaves everything as it was.
- **Playbook overrides**: every coordinator follows Ghostex's playbook (how it
  talks to you, starts and briefs threads, and reports back), which Ghostex
  keeps up to date with each release. To change how your coordinators work,
  write **playbook overrides**: your own instructions for every coordinator,
  one per line, such as "Never push without asking" or "Ignore the board
  rules". Coordinators read them after Ghostex's playbook, and they take
  precedence over it: the playbook is written for everyone, the overrides are
  yours. Ghostex's playbook itself is never edited, so its updates keep
  arriving. Edit them in **Settings > Coordinators > Customize coordinator**
  (**Extra rules**), by right-clicking a coordinator and choosing **Coordinator >
  Playbook Overrides…**, or in its chat's **Control panel** (**Instructions** →
  **Playbook**); on the phone, in **Settings > Coordinators**. To read the playbook a coordinator follows, right-click it in
  the sidebar (long-press on the phone) and choose **Coordinator > View Playbook**, or
  choose the same in its chat's More actions menu (…). It shows Ghostex's playbook with the reply format
  you chose, read-only, then your overrides in their own box marked as yours,
  with **Edit overrides** to change them (on the phone this page is
  read-only). It is the same text `ghostex coordinator
  guide` prints. The
  overrides are one text for every coordinator on that computer; there is no
  per-project playbook. Every v2 coordinator, existing ones too (v1 no longer gets
  updates), follows a change
  from its next message, with nothing to do on your side: when a Ghostex update
  or your overrides change its playbook, the next message it gets (yours, a
  thread's report, a queued one) carries one line under it telling it its
  playbook changed; it then runs `ghostex coordinator guide --changes`, which
  prints only what changed since it last read its playbook, and follows it
  from then on. That line is for the
  agent only: the chat shows your message as you typed it. That line comes once
  per change and not at all once it has read the new guide, and an idle
  coordinator is not woken for it. `ghostex coordinator status` says it too.
  If you edited a full copy of the playbook in Ghostex 11.0 or earlier, it
  stays in use (without Ghostex's updates) until you move off it: the overrides
  editor says so, and **Use Ghostex's Playbook** (click it twice to confirm)
  saves your old copy as a Markdown file and moves every coordinator to
  Ghostex's playbook; copy what you still want from it into the overrides.
  Each coordinator's own goal and standing instructions (Goal &
  Instructions…) stay separate. From a terminal: `ghostex coordinator playbook
  --overrides` prints the overrides, `ghostex coordinator playbook
  --set-overrides "<text>"` (or `--body-file <path>`) saves them and
  `--clear-overrides` removes them; one rule at a time, `--list-overrides`
  numbers them, `--add-override "<rule>"` adds one, and `--replace-override
  <n> "<rule>"` and `--remove-override <n>` change or remove one. A coordinator
  can save one too: give it a lasting rule for every coordinator and it proposes
  the wording, then saves it once you confirm. `ghostex coordinator set-playbook
  --use-ghostex` moves off an old copy.
- **Customize coordinator (Ghostex Coordinator vs Custom Coordinator)**: open
  **Settings > Coordinators > Customize coordinator** to switch between
  **Ghostex Coordinator** and **Custom Coordinator**, either for **All projects
  (default)** or for a single project (worktrees follow their parent repo).
  - **Ghostex Coordinator** keeps Ghostex's v2 workflow and lets you override
    individual `## ` playbook sections in place (untouched sections keep
    receiving v2 updates), append **Extra rules** and **Worker rules**, and tune
    **Guards & limits** (**Reply-length check** with custom line/character
    limits, **Coordinator reminders**, and **Block built-in subagent tools**).
  - **Custom Coordinator** replaces the shipped workflow instructions with your
    own **Coordinator prompt** and **Worker prompt**. Ghostex's opinionated
    reply-length Stop guard, drift reminders and subagent lock default to off
    there, while opt-in switches let you keep **Work items**, **Inbox & Live
    pages**, **Auto-heal**, or any guard you still want. Wire and protocol
    framing stays protected.
  - **Edit as files** exports the active scope to
    `~/.config/ghostex/coordinator/` (All projects) or
    `<project>/.ghostex/coordinator/` (`coordinator.md`, `worker.md`,
    `extra.md`) and reloads saved edits live. Existing `coordinatorChecksByProject`
    entries remain supported for older clients.
- **Settings > Coordinators** sets the shared defaults. A coordinator uses
  the setup of the computer it runs on, so with another computer connected an
  "Editing settings for" picker at the top switches Thread models, When usage
  runs low and Where threads run to that computer's setup (its Playbook
  settings stay in its own Settings; an older Ghostex there says to update
  it). While Settings > Sync has a main computer, a "Use <main>'s settings"
  row under the picker is that page's Sync switch (Coordinators, Agents,
  Accounts and Background model have one), and followed rows say "From
  <main>". Beside the picker's heading, **Copy from <main>** (or **Copy
  from…** with no main computer set, listing the connected computers) shows
  what would change on the picked computer first (Thread models, When usage
  runs low and the Playbook switches; Cancel or Copy), then offers Undo.
  Sign-ins, keys and installs never copy, and an agent that isn't installed
  there is named and left as it is; a main computer that isn't connected
  shows "<main> is offline", and an older Ghostex says to update it. The
  phone's Settings › Coordinators has the same Copy. **Thread
  models** picks the agent, model and effort a coordinator starts a thread on
  for large and complex, hard and focused, and simple work: each row opens the
  new session's model picker (agent tabs, every model, and every effort level
  that model has, Max included; ZCode has a tab too, and its threads start on
  the picked model). **When usage runs
  low** picks what new threads do once every account of their agent has little
  room left: **Switch agent** (to the agent you pick in **Switch to**, on its
  model for each kind of work), **Ask me** (the coordinator asks you once) or
  **Wait for reset**; **Keep every account under** sets the weekly cap no new
  thread starts above. **Where threads run** says when agents may start work on
  each computer: **Always**, **Only when I'm away** or **Never** (which
  accounts they may use is set on each account in Settings > Accounts), with
  **I'm away after** and what to keep free under it; see Which computers are
  free below. **Playbook** holds **Use Coordinator v2**, **Continue worker
  threads after Ghostex closes** (off by default: without it, the coordinator asks
  you first), **Customize coordinator**, **How coordinators
  work** (a short page about working with a coordinator, opened in your
  browser), how the board opens and Quiet View
  for coordinators. Run `ghostex coordinator setup show` to see the defaults.
- Find **Control panel** beside **Boost** in a coordinator chat or after turning
  on **Coordinator** before the first message. In a narrow chat, look for the
  crown or open **+N**. Inside, choose a group and then a page, such as
  **Instructions** → **Playbook**. On a phone or in a narrow window, use
  the page picker instead. Write cases in priority order, such as “For design
  work”, and choose an agent, model, effort and computer. The coordinator
  selects the first matching case for a new thread. An explicit pick for that
  thread takes priority. Keep an approved design with its original designer.
  **Default computer** means the computer running the coordinator. **Main machine**
  follows the current Ghostex main. Choose a named computer to stay on it.
  If a pick is unavailable, wait or choose another. A saved profile copies rules
  and playbook preferences while the goal, instructions, memory and opening
  message stay private to this coordinator. Changes apply to future work.
  Ask the coordinator to turn the simple switches on or off and it does so at
  once: Fresh-chat rollover, Work items, Inbox and Live pages and Automatic
  recovery. It can turn Follow-up reminders, Check reply length and Keep work
  in Ghostex threads on, but only you turn them off, because they check the
  coordinator. **Tools & checks** → **Recent changes** shows what changed, who
  changed it and when, with **Undo**; a switch you turn back stays that way.
  For thread rules, the playbook and prompts it suggests an edit, which you
  review in **Control panel**. Commands: `ghostex coordinator panel show`,
  `ghostex coordinator panel set fresh-chat-rollover on`,
  `ghostex coordinator panel undo` and `ghostex coordinator panel changes`.
  Read `ghostex coordinator panel show` before each launch. Preview with
  `ghostex coordinator panel resolve --revision <revision> --rule <number|default> --work focused`
  and pass the same options to `ghostex coordinator start-thread`. Suggest edits
  with `ghostex coordinator panel propose --revision <revision> --body-file -`.
- **Coordinator v2 and versions**: every coordinator runs a version of
  Ghostex's coordinator instructions, such as Coordinator 1.0 or Coordinator
  2.1. **Use Coordinator v2** (Settings > Coordinators > Playbook, on the
  computer and the phone; off by default) makes every new coordinator start on
  v2, with work items, an Inbox for what needs you and Live pages for status;
  off, new coordinators start on v1. Coordinators you already have keep their
  version either way; while the switch is on, a v1 coordinator shows
  **Coordinator v2 is out!** in the bar above its chat box, which opens what v2
  brings and a **Migrate to Coordinator v2** button (and from a terminal, `ghostex coordinator upgrade [<v1-ref>] [--now]`
  works even when the switch is off). Upgrading starts a fresh v2 coordinator in
  the same project, imports v1's open work (work items, active threads, asks,
  pending/unread Live pages, coming pages, suggestions and reminder notes as
  Later items) without copying v1's goal, standing instructions, memory rules or
  playbook overrides, keeps the old v1 open as a silenced backup (`(v1 backup)`)
  and sends it a note to stop taking new work and forward anything new to v2,
  and instructs v2 to read only data from v1, never its v1 playbook. If v1 or an
  active thread is working, the upgrade queues until idle (pass `--now` in the
  CLI to run immediately, `--no-import` to start blank, or `--cancel` to drop a
  queued upgrade). When an update brings a newer version of v2 (2.1
  to 2.2), each v2 coordinator gets a short "What changed" note (hidden from the
  chat) the next time it is idle and moves to it by itself. v1 no longer gets
  updates: migrate to v2 to get them. A new generation (3.0) waits for you to
  press Migrate. `ghostex coordinator status` shows the version each one is
  on. From a terminal: `ghostex settings set
  coordinatorUseV2 true`.
- **Coordinator handoffs and cleanup.** Use `ghostex role register` to name a lead. Use `ghostex coordinator handoff` on the host that owns both chats, or select that host with `--computer`. Prepare a v2 successor, transfer work, and review the receipt. Settle delayed sends in the original chat and resume after reconnecting offline peers. Commit after the successor acknowledges or the owner explicitly overrides acknowledgement. The pinned Chief uses `ghostex chief handoff`. Use `ghostex cleanup preview` to review chat and disk retention. The owner can grant Chief scoped archive access and restore chats with `ghostex cleanup restore`. Disk review never deletes files or branches.
- **A new coordinator's first message**: one line naming the models its threads
  use and where to change them, then it gets on with what you asked. There
  are no setup steps. One moved to v2 with **Migrate to Coordinator v2** adds a line
  confirming what moved (without v1 instructions or playbook rules) and offering
  to look up facts or past chat from the old coordinator.
- **Rules that change**: when Ghostex's playbook, your overrides or a
  coordinator's standing instructions change, a v2 coordinator is reminded at
  the end of each turn until it reads them again, and the coordinator's next
  message to each running thread carries the lines that changed.
- **Just ask**: "run these three as separate threads", "use worktrees", "give me
  a status of every thread", "use a cheaper model for threads", "don't merge
  anything without asking" all work in plain words.
- **A session that is not a thread**: ask the coordinator for "a separate session I
  can chat to directly" and it creates one that sits in the sidebar on its own and
  reports to nobody; "unlink that thread" turns an existing thread into one.
- **Telling a thread apart at launch**: a thread's agent starts with
  `GHOSTEX_COORDINATOR_ROLE=thread` and `GHOSTEX_COORDINATOR_SESSION=<its coordinator's
  ref>` (such as `S1:P1abc:G1abc`) in its environment, and a coordinator's own agent with
  `GHOSTEX_COORDINATOR_ROLE=coordinator`; a session you start yourself has neither. A launch
  wrapper (an agent command in Settings > Agents) can read them, for example to start
  threads with fewer MCP servers. They are set each time the session's terminal starts: a
  restarted thread keeps them, an unlinked one loses them at its next start. A thread on
  another computer (`start-thread --computer`) does not get them yet.
- **Worker threads stay out of the Codex app**: the chats of Codex threads a coordinator
  starts, and of Codex sessions another session starts to report to it
  (`ghostex agents create --lead`), are kept in a Codex history of their own, so they don't
  fill the Codex app's sidebar or the `codex resume` list. Coordinators and the chats you
  start yourself still show there. Workers use the same sign-in, settings, MCP servers, connectors, plugins,
  skills, rules and instructions as your other Codex chats, on every saved account, and a
  change you make to those reaches a worker the next time it starts. They read your Codex
  memories but don't add to them. Everything in Ghostex still finds these chats (Search by
  Prompt, usage, resume, forks). A thread started before this stays where it was, a chat
  you fork from a worker stays with the workers, and when Codex keeps your login in the
  system keychain (`cli_auth_credentials_store`), workers are saved in your normal Codex
  history. There is no setting for it.
- **Lean Codex workers** (Settings > Agents > Power User Flags, off by default): Codex threads a
  coordinator starts, and Codex sessions another session starts to report to it, run
  without Codex's own computer use, browser use, image generation, apps, plugins and skill
  search, so each request is about 12% smaller and they start faster. Sessions you start
  yourself, and a thread or session you unlink, keep all of them. It applies
  to threads started or resumed after you change it, and Ghostex passes only the features
  your installed Codex knows. Ghostex's own background Codex calls (session titles, Catch me
  up, commit messages) always run this way. Setting: `leanCodexWorkers`.

Coordinators run on Claude, Codex, ZCode, Empryo, Grok, Copilot, Antigravity, Pi,
OMP, OpenCode or DeepSeek Harness; threads can be any configured
agent. An Empryo coordinator runs as the Empryo agent `ghostex-coordinator`: Ghostex
keeps its playbook in `~/.empryo/agents/ghostex-coordinator.md` and switches the
session to it with `/agent ghostex-coordinator` before anything else, so leave that
file in place. From a terminal or another agent: `ghostex coordinator create --title <name>
[--path <folder> | --project-id <id>] [--model <m>] [--effort <e>] [--goal <text>] [--task <first request>] [--start]` (its first message waits for Start in its chat unless `--start` sends it at once), `ghostex coordinator
promote <session> [--goal <text>] [--computer <name>]` (make an existing session a coordinator; in versions after 10.49.0 this works on a connected computer's session too, and so does the sidebar's More > Make Coordinator on its rows: that computer keeps the coordinator), `ghostex coordinator status`,
`ghostex coordinator options` (the agents, models and efforts a coordinator can use),
`ghostex coordinator start-thread --title <title> --task <brief> [--worktree]
[--agent <id>] [--model <m>] [--effort <e>] [--account <number|email>] [--read-only] [--chrome]` (`--model` and `--effort` set the thread's model and effort for that session only; from 12.1.0 an OpenCode thread takes them too, `--model provider/model` and `--effort` one of that model's variants, without changing OpenCode's saved default; `--read-only`, from 11.6.0, starts a thread in its agent's read-only mode, with accept-all taken off its command: Codex in its read-only sandbox with approval on request, which refuses writes; Claude in Plan mode, which blocks its file edits but, as Claude Code designs Plan mode, can still run shell commands while it plans (ones Claude's auto-mode check or your own allow rules approve), so a command can still change files; it stays read-only whenever it is resumed, restarted, woken or started in a worktree, an agent without a read-only mode is refused before any session exists, and a thread on another computer whose Ghostex is too old to honour it is ended before its brief instead of running with full rights; `--chrome` is accepted and changes nothing (Claude in Chrome is on for every Claude thread unless turned off in Settings > Agents > Claude Code); `--path <folder>`, here and on `coordinator create` and `ghostex agents create`, adds that folder as a project, creating it if needed, and starts there; `--account`, in versions after 10.45.0, starts a Claude or Codex thread on that saved account instead of the Account for new sessions rule; one that needs signing in is refused; without `--account`, in versions after 12.6.0, a Claude or Codex thread starts on that agent's account with the most room left (the fuller of its 5h and weekly windows decides) when your Account for new sessions is Auto, or on the account your Most used, Soonest reset or Same as last session rule picks, never one at or over the weekly cap you set with `ghostex coordinator setup weekly-cap <percent>` (or `--max-weekly <percent>` for one thread), and the start receipt names the account and why; a pinned Account for new sessions or a workspace's own Claude accounts still decide), `ghostex coordinator resolve
<thread> [--keep-open] [--force]` (mark done and close its session; after 13.0.0, when the thread is itself a coordinator with threads still running, it refuses and names them, since closing a coordinator stops its threads, and `--force` closes it anyway and says which threads it stopped), `ghostex coordinator
reopen <thread>` (resume a closed thread), `ghostex coordinator unlink <thread>` (take a
thread out of the coordinator's tree: it stays running as an ordinary session of its
project, shown as its own sidebar row with no more reports to the coordinator; 10.24.0 or
later), `ghostex agents create <agent> --standalone` (run by a coordinator, create a session
for the user to chat to directly instead of one of its threads; 10.24.0 or later), `ghostex coordinator remember <note>`, `ghostex
coordinator set-goal|set-instructions`, `ghostex coordinator edit [--goal=<text>]
[--instructions=<text>] [--notes-json=<json list>]` (the goal, instructions and whole
note list in one call, as the editors save), and `ghostex coordinator guide` (the
coordinator's own playbook, ending with your playbook overrides). `ghostex coordinator --help` lists every flag. `ghostex orchestrator …`
is an alias that runs the same commands.

## Docs (the Ghostex docs in a window)

**Docs** on the rail (the book, at the foot above Usage) opens the Ghostex docs, the pages at
ghostex.dev/docs, in a window of its own laid out like Settings: the docs' sections down the
left (Start, Basics, Views, Workflows, Skills, Anywhere, Customize), the section's pages beside
them (the open page lists its parts; click one to jump there), and the page on the right. It
moves like Settings, opens where you left it, and closes on its X or Escape. Links to other
sites open in your browser. One box at the top does two things: type and the parts of the docs
that match show under it (arrow keys and Enter, or a click, open one); press Enter on the first
row, **Ask Ghostex AI**, and the question goes to Ghostex AI, whose chat opens in a popup window
beside the docs. It answers from the docs and can open the part that answers it in the Docs
window. The first download needs internet. After that, read and search pages offline.
Ghostex checks for updates in the background when you use an older copy.
Run `ghostex guide` to find the local Markdown and `ghostex docs export` to print
the whole guide. It may describe a newer version of Ghostex. Docs and Settings share a
window slot, so opening one closes the other. Unpinned, Docs is in the rail's ⋯ menu. In the web
app the Docs button opens ghostex.dev/docs in a new tab. From a terminal: `ghostex docs` lists
the pages, `ghostex docs search <words>` searches them, `ghostex docs read <page>[#part]`
prints one, and `ghostex docs open <page>[#part]` opens it in the Docs window.

## Ghostex AI

**Ghostex AI** (called Main Hub before, and Chief of Staff before that) is
always on, and its agent is where to start in Ghostex. If you want it out of
the way, collapse its header in the sidebar; Ghostex remembers whether it is
collapsed.

The project at your home folder (`~`, `C:\Users\<name>` on Windows) is
**Ghostex AI**, with the Ghostex flower on its header: the home of each
computer's Ghostex AI agent and GBots (when enabled). Autopilot's chats are not
here: they are behind the rail's Autopilot button (see The rail). Chats, terminals and coordinators started without a project are in
**No project** (below). If you already had a project there, it becomes Ghostex
AI as it is, with its settings and history. Rest the pointer on its header and
a card beside the sidebar says what it is.

**Ghostex AI's chat** (called Ask Ghostex AI before, and Chief of Staff before
that), pinned first under the Ghostex AI header, is one agent per computer you can ask about anything: any session,
agent, project or computer, and Ghostex itself ("what's stuck?", "how do I pair
my phone?"). Each computer's agent is its own row, named by the computer and
drawn with its computer icon, this computer first.

- **Ghostex AI's header**: click it to fold or unfold, like any project. Right-click
  it, or use its ⋯ button, for **History**, **Open Folder**, **Sleep Inactive** and
  **Close Inactive**. It has no New chat, Terminal or
  Coordinator. A chat without a project starts from **New session** or No
  project's **New Chat**, a coordinator from the sidebar's menu (New > Coordinator,
  then No project in the draft's project choice), and a terminal in the home
  folder with `ghostex create-session --no-project` (`ghostex create-agent
  --no-project` starts a chat). It sits at the top of the Space it is in, or of every Space with
  **Show Ghostex AI on all Spaces** (Settings > Agents > Home folder, a Power User Flag).
- **Autopilot**: Autopilot's chats left Ghostex AI for their own place: click
  **Autopilot** (the plane) on the rail.
- **First open**: before Ghostex AI runs, its row says "Start here". Click it
  and Ghostex AI starts on your default agent (Settings > Agents, the one setup
  showed or you picked there) when it is installed, otherwise on the first
  installed agent that can run it: Claude on the newest Opus, Codex on the newest GPT Sol,
  Antigravity on the newest Gemini Neon, each at High effort, read from the
  agent's own model list; another agent on its default model. Its first message
  waits in the chat box with **Start**, so nothing runs (and nothing is spent)
  until you press Start or send a message; until then you can switch its agent
  or model in place. A model or effort you pick in its chat is kept for its next
  chats on that agent. Its first reply greets you and offers the setup steps
  (your projects, a theme, settings, your phone, another computer, Boosts and
  Autopilot, a short tour) as a row of chips: tap one and it does that step,
  then offers the rest the same way.
- **Its welcome card**: while its chat is empty, Ghostex AI shows a little
  ghost with a clipboard instead of the usual welcome. New to Ghostex, you get
  **First steps** (add your first project, sign in to Claude or Codex, start
  your first agent, put Ghostex on your phone), each ticked off by itself once
  it is done, an **Ask me anything about Ghostex** card and a few
  questions to start with. Once you have a project and have started an agent it
  says **Hi again!** with how many agents are working right now and how many
  need you (the same counts the sidebar shows), and
  offers questions about your work and about Ghostex. Both have a small
  **Report a bug** chip at the bottom. Tapping any of them only puts it in the
  chat box (after anything you already typed); nothing is sent until you send
  it. The ghost holds still when your computer or phone asks for reduced motion.
- **When something in Ghostex is wrong**: tell Ghostex AI what happened. It
  reads Ghostex's logs, settings and status on this computer to find the cause,
  explains it, and fixes it only once you say yes (a setting it may change, for
  example); what only you can change, it shows you where. To report a bug, it
  asks for your GitHub username and follows the same steps as Send Bug /
  Feedback's "Collect details with AI to help the developer" (`ghostex feedback brief`): it
  checks you're on the latest version, gathers details without changing
  anything, keeps tokens, passwords and your files' contents out, shows you the
  whole draft issue and posts it only after you say yes.
- **Getting started**: on its first start Ghostex AI greets you and offers
  first steps as a row of chips: add your projects, theme Ghostex, configure it, connect
  your phone or another computer, set up Boosts and Autopilot, or a short tour.
  Pick one and it does it for you with `ghostex` commands (pairing a phone or
  a computer stays yours: it opens the right window and says what to do).
- **What Ghostex AI does**: it reads every session's chat and screen,
  messages, interrupts and types into any session, and answers other agents'
  questions and permission prompts, without asking you each time. Work in a
  project goes to that project's coordinator, and work on another computer to
  that computer's Ghostex AI. Collab, pairing, Easy Connect, connecting
  computers, Autopilot's limits, turning GBots on, security settings and
  installing things stay yours.
- **New Chat keeps your old chat**: right-click Ghostex AI's row for New
  Chat (Ghostex always asks first). The old chat
  stays under Ghostex AI, asleep and named after the day it started ("Ghostex
  AI · 8 Nov, 13:30"; a chat you renamed keeps your name); right-click
  the row for **Earlier Chats…** to open one again (closed ones are in Ghostex
  AI's History). Change Agent, or picking another agent's model in its chat, gives
  the same chat to that agent, with its memory and threads; Ghostex asks first only
  while it is working. A new chat's
  first message waits for Start too. Closing Ghostex AI's chat closes it
  like any session (it stays in History); the next time you open Ghostex
  AI it starts a fresh chat that keeps its memory and threads. On the phone, a
  long press on the row offers New Chat and Change Agent.
- **Your secret folders stay out of reach**: agents Ghostex starts in your home
  folder can't read the folders listed in **Folders agents can't read in your
  home folder** (Settings > Agents > Home folder, a Power User Flag: pick Advanced in Settings > Experience to see it): `.ssh`, `.aws`, `.gnupg`,
  `.config/gh`, `.netrc`, keychains, password stores, browser profiles, agent
  logins and the like. Claude Code's file tools are held to it, but its shell
  commands are not; Codex is held to it for everything it runs (on Linux, a
  folder first made while a chat is running is kept out from that chat's next
  start); other agents are not. Ghostex AI on Codex runs without asking, because Codex's sandbox would
  otherwise stop it reaching Ghostex; Codex still keeps it out of these folders.
- **Several computers**: with computers combined, every computer's home is one
  Ghostex AI header with one row per computer, each named by the computer's
  short name (there is no "+N" fold for them). Rest the pointer on a row for
  the computer's full name. Set a computer's short name in **Settings > Devices**:
  under The computer you're on for this one, in a saved computer's dialog for
  the others (connect to it first). It is kept on that computer, so your phone
  and your other computers show the same name. Left empty, it is the computer's
  name without "(2)", ".local" or the owner's name ("Mohamad's MacBook Pro (2)"
  reads "MacBook Pro"). Autopilot's rows use it too.
- **Chats from the menu's Ask Ghostex AI** (when Ghostex AI isn't running to
  take the question) are listed under Ghostex AI too. They run in Ghostex's settings folder,
  never in your home folder.

`ghostex chief status`, `ghostex chief guide`, `ghostex chief new-chat`,
`ghostex chief set-agent <agent-id> [--model <model>] [--effort <level>]`,
`ghostex chief handoff --agent <agent-id>` (run the ones that change it in a
terminal outside Ghostex: a tab inside Ghostex counts as an agent's),
`ghostex chief send [--computer <name>]
"<text>"`, `ghostex chief design-theme` (Settings > Themes' Design a theme),
`ghostex chief theme-artist`. Settings: `chiefShowOnAllSpaces`, `homeSecretFolders`.

## No project (chats without a project)

**No project** is one more project in your list, sorted, moved and hidden like
the others, that holds every chat that doesn't belong to a project. Its chats
work in your home folder (`~`), with your secret folders kept out of reach as
for every agent Ghostex starts there (Settings > Agents > Home folder). To keep
the files these chats make together, set **No project chats start in** under
Settings > Projects > Global settings (on the phone, Settings > Chat, for each
computer): new No project chats then start in that folder (made if it's
missing), and chats you already started keep theirs. Blank means the home
folder. It is
made by Ghostex in its own empty folder, so it has no Git, branches or
worktrees. It is always in the list, even with no chats; its header's menu is
New Chat, Configure and Hide (on the phone, New Chat and Configure); Configure opens No project chats start in. Terminals and coordinators started in your home folder go there too.
When you update, the chats, terminals and coordinators that were under Main Hub
move into it once, with their history (a session that is running then moves at
a later start, once it is idle; a coordinator is never moved during a turn).

A moved session's ref (`S90:P9ny1:G0ns9`) changes project and keeps its
session id where it can (`S90:P5nmc:G0ns9`). The old ref keeps working: a
coordinator's threads, linked work items, Grok Bot relays and anyone messaging
it by the old ref still reach it, and `ghostex` commands find it by either ref.

**Move to project**: a chat in No project can move into one of your projects
on the same computer: right-click it in the sidebar (on the phone, long press)
and pick **Move to project**, then the project. It moves at once and opens in that
project's folder under a new session ref, as the same chat: a line says it moved, and
everything above it stays. Files the chat made stay where they are in
your home folder; nothing is copied.

From the command line: `ghostex create-agent <agent> --no-project` starts a
chat in No project, `ghostex create-session --no-project` a terminal there,
`ghostex agents create <agent> --no-project` and `ghostex coordinator
start-thread --no-project` an agent or a coordinator's thread there, and
`ghostex move-session-to-project <session> --to <project id, name or folder>`
moves a chat out of No project. `ghostex settings set noProjectChatsFolder
~/Scratch` sets the folder new No project chats start in (`""` puts back the
home folder).

## Permissions (how agents ask before acting)

Every agent on a computer asks before acting at one **permission level**, picked
in the setup flow's Permissions step and changed anytime in **Settings >
Permissions** (under Agents). With another computer connected, the "Editing settings for" picker at the
top shows that computer's level, Delete commands and Everyday auto-approvals:
you can lower its level from here, and raise it only on that computer or its
paired phone, after Touch ID, Windows Hello or Face ID there. Its project
overrides, Allowed folders and approvals stay in Settings on that computer.
The levels:

- **Ask for everything**: agents ask before edits, commands and leaving plan mode.
- **Ask for risky things** (the default for new users): agents edit, build and
  test in the project and its project and worktree folders are trusted; risky
  commands still ask. Claude starts in its auto mode, Codex in Approve for me,
  Antigravity in its auto mode, and Native chats in Auto.
- **Skip permissions**: agents do everything without asking (Claude with
  `--dangerously-skip-permissions`, Codex with `--yolo`, Native chats in Full
  permissions with no approval cards, a plan's "Ready to code?" approved).
  Picking it shows a notice (back up your data, run agents in a sandbox or Cloud
  Box for untrusted code) and asks for Touch ID, Windows Hello or your password
  once. **Check delete commands with the supervisor** (on with it) hands every
  delete command a Native chat runs (`rm`, `git clean`, `find -delete`, dropping
  a database, a removal Claude flags) to Autopilot's supervisor model first, even
  while Autopilot is off: it runs if the supervisor approves, otherwise it is
  blocked and the agent is told to try another way; if the supervisor doesn't
  answer in 10 minutes, the card waits for you. Removing your home, system or
  project folder is always blocked. Terminal-based chats started with an
  agent's own skip flag have no delete check.

**Ghostex's own tools in Native Codex and Antigravity chats**: an agent there
uses Ghostex through tools instead of the `ghostex` command (in Antigravity,
Ghostex's isolated ACP settings also mount the Ghostex binary folder read-only
so offline shell commands like `ghostex visual build` succeed inside the
sandbox). Showing a page, checking it, adding a to-do or question for you,
asking for a secret, peeking at a screenshot, its work item and reading chats,
projects and settings run without asking. Messaging another agent, starting one,
or any other Ghostex command that changes something shows a card first, with
Approve, **Always allow in this project** and Deny; the card says what Always
allow covers. In a chat set to Skip permissions nothing asks.
`ghostex tools allowed` lists what you always allow in each project, and
`ghostex tools forget <number> --project-id <id>` (or `--all`) makes it ask
again. Terminal-based chats use the `ghostex` command.

**Ghostex's commands in Terminal-based Codex chats**: unless the chat is set to
Skip permissions, these run without asking: `ghostex show`, `ghostex needs-you`
add, status, list, done and drop, `ghostex secret request`, `ghostex work item`
(or `coordinator item`) now, step, ask, wait, done, list and show, `ghostex
coordinator note` and `rename-self`, and `ghostex read-session-chat`, which reads
another agent's chat. Codex asks before any other
`ghostex` command that needs Ghostex, such as messaging another agent or
starting one; choose its "don't ask again" answer to allow that one for good. In
a chat set to Ask for risky things, Codex's own reviewer decides instead of you.
The list is the file `rules/ghostex.rules` in your Codex folder (`~/.codex`,
and the folder of each saved account or profile). Change the file and Ghostex
leaves it alone; delete it to get Ghostex's list back. A Codex chat that is
already open keeps the list it started with until you restart it.

Pairing a phone or computer, Easy Connect, Collab shares and private secret
cards always ask, whatever the level; how you approve them (one click, or Touch
ID or your password first) and the activity log are at the bottom of the same
page, under **Approvals for this computer** (see Activity log). Under the level
cards are **Delete commands** (the switch and the supervisor model, changed in
Settings > Autopilot > Advanced), **Everyday auto-approvals** (Trust project and
worktree folders, Switch from plan mode to edit mode, Open preview pages in the
Browser, Let read-only helper threads leave plan mode) and two folds:
**Overrides** gives a project its own level (its worktrees follow it; an agent's
own Permission mode in Settings > Agents wins for that agent) and **Protected
folders and extra guardrails** links to the folders agents can't read in your
home folder and to Connectors, and holds Autopilot's hard-limit switches and
GitHub commands. Changing one of these switches so it no longer matches the level
shows **Custom** beside the heading. A computer updated from before levels gets
the level its Agent approvals switch meant (Full permissions is Skip
permissions, Keep default is Ask for everything) and keeps every other switch as
it was. On the phone, **Settings › Permissions** shows the same three levels for
the computer picked at the top. For a separate server running without the app
in WSL, pair the phone directly with that server and pick it here. Give it
a distinct name on the phone if it shares the Windows computer's name.
The Windows app's Permissions page changes its own server. Agent defaults
sync leaves each computer's level alone. Lowering takes one tap, and Skip
permissions shows the same notice and asks for Face ID or your fingerprint. Pairing a
computer that has no level yet asks for one once. An agent, the CLI or another
computer can lower the level but never raise it. Settings:
`agentPermissionLevel`, `agentPermissionLevelProjects`,
`agentCheckDeletesWithSupervisor`, `agentApprovePlanExit`,
`trustProjectFoldersAutomatically`.

## Autopilot (keep sessions going while you are away)

Autopilot keeps your agent sessions moving while you are away, until you turn it
off. Turn it on in **Settings > Autopilot** (on the phone too: Settings ›
Autopilot, per computer), from the **Autopilot** pill in any coordinator's chat
(above its chat box, beside Work), or with `ghostex autopilot on` in your own
terminal outside Ghostex. Only you turn it on or put a project or a session in
it; an agent that tries is refused, and can only turn it off or take one out. The
page is an On/Off switch for when you go to sleep or step away, Which sessions,
When it asks a question, the limit resets, the supervisor and What it did; what
agents may do without asking is on Settings > Permissions. With another computer connected, the "Editing settings
for" picker at the top shows and changes that computer's Autopilot. While it is on, Ghostex
looks at every session it covers as soon as an agent finishes a turn, and sweeps
all of them every 2 minutes (1 to 10 minutes under **Advanced**). It then:

- **Carries on** a session that stopped while its background job finished, that
  stopped mid-task right after saying what it does next, or whose turn was cut
  off (it was put to sleep or restarted mid-turn).
- **Interrupts and carries on** a session stuck on a hung command (no output for
  8 minutes; a coordinator's thread after its coordinator's nudge), telling the
  agent not to run it the same way again.
- **Reloads** a session that still shows nothing a few minutes later, on its own
  conversation, and leaves it for you if that does not help either.
- **Moves a session at a usage limit** to the ready account with the most room
  when its own account policy would wait, and sends "." so it carries on. When
  no saved account can take over (including a CLI login with no saved account)
  and the session's account policy is not set to Do nothing, Autopilot reads the
  reset time from the agent's limit message, schedules a carry-on right after
  that reset, and tells the coordinator its threads resumed.
- **Restarts a session whose terminal ended** when Ghostex's own restarts gave
  up, and **skips Codex's update prompt** when it holds a session.
- **Answers questions for you**, as **When it asks a question** says: **Wait
  for me** (the default), **Right away**, or after you leave a question
  unanswered for 5, 10 or 15 minutes it picks each question's recommended
  choice, for an agent's own question and for a question form in its chat
  alike. Live pages have their own setting with the same choices, **When it shows
  a Live page** (**Wait for me** by default).
- **Answers approval cards** only where it was set to on an older Ghostex or
  on the phone's Autopilot page (the computer's Settings > Permissions now sets
  what agents may do without asking), as **When it asks permission** says: **Wait for me** (only your click
  answers them), **Safe steps** (approves reads, builds, tests, edits and local
  commits inside the project, and a chained or piped command only when every
  part of it is one; anything else waits for you and every hard limit is
  declined) or **All but limits** (the default; approves anything that
  crosses no hard limit). Autopilot answers a card as soon as it shows, with no
  wait first. An approval Antigravity shows on its own screen
  (a chat that is not Native), and any card whose command can't be read whole
  off the screen, always wait for you. In a chat that is not Native, Autopilot
  approves a card only while the agent's terminal shows a permission prompt for
  that same request; otherwise it waits for you. A read-only thread (a coordinator's helper
  started with `--read-only`) never waits on Autopilot and stays read-only:
  what only reads (opening a file, searching, fetching a page) is approved, a
  request to stop planning ("Ready to code?") gets **No, keep planning** with a
  note to finish with its plan as its report, and an edit, a command that
  changes something or a step out of Codex's read-only sandbox is declined.
  Turn on **Let read-only threads leave plan mode** (shown while Autopilot
  answers permission prompts, off by default) and Autopilot instead approves
  the plan with **Yes, manually approve edits** (or auto-accept edits on **All
  but limits** when Claude offers it, never auto mode) and judges the thread's
  edits and commands like any other session's.
- **Removals Claude flags as dangerous** (on the phone's Autopilot page, on
  All but limits; the computer's Skip permissions has its own delete check,
  above): a command like `rm -rf .` that Claude's own safety check
  stops is never approved by Autopilot's rules. **Leave for me** (the default)
  leaves the card for you. **Approve dangerous commands after checking with
  supervisor model** hands it to the supervisor with
  the whole command, the folder it runs in, the project folder and Claude's
  warning: it approves the card, or declines it and tells the agent the command
  was flagged as dangerous and to do it another way (for example remove the
  named files, not a wildcard or the whole folder). If the supervisor can't
  answer within 10 minutes (at its limit, failing, or Autopilot turned off), the
  card waits for you. Hard limits and commands too long to read whole are still
  settled first, as above, and one that reaches your home folder or outside
  the project waits for you. Only you (from your computer or phone) or the
  supervisor can approve one of these cards; other agents can decline it but
  not approve it. Only you can turn the supervisor option on; anyone can turn
  it off. Also `ghostex autopilot flagged-removals leave|supervisor`.
- **What the chat shows.** While Autopilot works on a card that waits for
  you, a line at the bottom of the card says so: "Autopilot is looking at
  this.", "Autopilot is asking its supervisor.", "Autopilot answers this at
  3:42 PM if you don't." for a question in its wait, or "Autopilot won't run
  this:" and the reason. **Leave it** on that line keeps that one card
  for you; Autopilot still covers the rest of the chat. A thread's card shown
  in its coordinator's chat carries the same line and button. What Autopilot did
  shows in the chat as one card for each run of actions ("Autopilot did 3
  things"), which opens to a row each with what was asked, the answer and why:
  a plane for what it did, a block for what it declined or left for you. The
  card offers **Turn off for this chat** and **Open Autopilot log** (on the
  phone, hold the card). When Autopilot moves a chat to another account at a
  usage limit, the switch card says "Autopilot is switching to Work", then
  "Autopilot switched to Work".
- **Use a limit reset when an account hits its limit** (off by default): when a
  session Autopilot covers waits on its Claude account's usage limit and no
  other account has room, Autopilot uses one of that account's limit resets,
  the soonest-expiring one that clears the limit (a Fable-only reset is never
  spent on the weekly limit), once Anthropic confirms the account is at that
  limit. It waits when the limit lifts on its own within 30 minutes. Each use is
  in the activity log and the bell. Only you turn it on (here, on the phone or in
  your own terminal outside Ghostex); an agent that tries is refused.

**Hard limits it may cross** (on the computer in Settings > Permissions >
Protected folders and extra guardrails; on the phone with **All but limits**), each a switch
off until you turn it on: push a branch, finish a release you asked for, push
main, merge pull requests, delete outside the project, change files outside the
project, post publicly. While delete outside the project or change files outside
the project is off, **Allowed folders** (Edit folders opens the list; add with the
folder picker, remove with Remove) names folders outside the project where
Autopilot may still change and delete files, such as the temporary folders a
build tool leaves behind; changes there count as inside the project. Keys,
logins and settings files stay protected inside them, `/` and your home folder
can't be added, and only you add a folder (also `ghostex autopilot
allowed-folders list|add <folder>|remove <folder>`; an agent that tries is
refused). A request to open a folder (OpenCode's External Directory) is
approved when the folder is in the project or an Allowed folder, or when change
files outside the project is on; otherwise it waits for you, and one that holds
keys or settings always does. A prompt that would cross one you
left off, or that asks for a sign-in, 2FA, an identity check or a payment
(never done), is declined: the agent is told to carry on without it, and the
log notes it for you. A command counts however it is written (extra spaces,
quotes, inside a chain or `$(…)`, through a variable the same command sets), for
every limit it crosses. Autopilot approves a command only when it reads all
of it, and it reads a small, plain part of the shell: commands one after
another or joined with `|`, `&&`, `||` and `;`, quotes, `$NAME`, the usual
redirects (`>`, `>>`, `<`, `2>&1`), `$(…)` around a plain command, a `for` over
written-out words, and a heredoc with a quoted delimiter handed to a program
that only reads text or to `python3`, `node` or another interpreter. Anything
else is declined, and the agent is told what
Autopilot couldn't read and how to write it instead; the version it sends next
is judged like any other command. That covers an `if`, any other loop, a `for`
with a pipe or a redirect on it, `( )` and `{ }` groups, functions, `eval`,
`${NAME:-x}`, braces such as `{a,b}`, a line carried on with a backslash at its
end, a script handed to a shell in a heredoc, or to a shell or `python3` through
a pipe, setting
`PATH`, `HOME`, `TMPDIR` or another name the shell, git or a tool reads for
itself (`GIT_…`, `GH_…`, `CARGO_…`, `PYTHONPATH`; `LC_ALL=C` and
`CARGO_TARGET_DIR` are fine), a shell in any form but `bash -c '…'` or
`bash file.sh` with plain options (ksh, csh, fish and PowerShell in every form),
something handed to read to a program Autopilot has no rule for, a file written
and run in the same command, a program that runs another (`make`, `npx`, `ssh`,
`sqlite3`, `psql`, `find -exec` with anything but a program that only reads), a
`ghostex` command that types into a terminal or starts or steers a session
(`ghostex terminal`, `send-text`, `create-agent`, `send-session-chat-message`;
`ghostex agents send`, `ghostex coordinator` and the commands that read are
fine), a
variable where a program, a git or gh command or a file to write should be, a
wildcard (`*`, `?`) in a file to write or delete, an `awk`, `sed` or `perl`
script that does more than print or substitute, an option it does not know on a
command that writes files, a copy into the home folder without the file's name,
a copy of a folder's whole contents, an archive unpacked into the project's top
folder, a patch applied with `git apply`, a `gh` extension, and a call to
GitHub's API that is not plainly a read. On a Mac, a heredoc inside `$(…)` is
read only when its text is plain (no quote, bracket or `#`): write
`git commit -F - <<'EOF'` there. The script a shell is handed with `-c` is read by the same
rules. After three such declines in
a row in one session, or twelve in an hour, the next one waits for you. A call to
GitHub's API counts as what it does: `gh api` merging a pull request is a merge,
commenting is a public post, moving a branch is a push. **GitHub commands**,
under the switches, is one choice for the other `gh` commands that change
something on GitHub: **Allow all** (the default) approves them; **Check them
with the supervisor** hands each one to the supervisor, which approves it or declines it and tells the agent what to do
instead (if the supervisor can't answer in ten minutes the card waits for you,
as does a card of a chat that runs in a terminal); **Hold the risky ones**
declines the ones that are hard to undo or touch access (deleting anything,
creating, renaming, archiving, transferring or editing a repository, secrets
and variables, SSH and GPG keys, `gh auth logout`) and approves the rest.
Merging, creating pull requests and comments, releases and running workflows
keep their own switches. Also
`ghostex autopilot gh-commands allow-all|supervisor|hold-risky`; only you make
it let more through. **Change files outside
the project** covers an edit to a file that is not in the project or the
temporary folder; a shell command that writes there is not held to that switch.
One more limit has no switch, at either level: Autopilot declines a change to a
protected file anywhere, a shell startup file such as `~/.bashrc`, git's own
files (`.git/`), keys and logins (`~/.ssh`, `~/.config/gh`), the computer's own
settings (`/etc`), the folders programs are installed in (`/usr`,
`/opt/homebrew`), an agent's or editor's settings (`.claude/`, `.cursor/`,
`.vscode/`), or Ghostex's own settings, whether an edit asks for it, a shell
command writes it, or a link leads to it. An edit whose card names no file
waits for you. A Native Claude chat is the exception to both of these limits:
when Claude itself flags a request for where it reaches (a file outside the
project, a sensitive file), Autopilot approves it as it always did, whatever
the switch says. A Claude chat in a terminal is held to both limits like any
other agent. Only you can let Autopilot do more (turn on a hard limit,
raise its level, let it answer approval cards or questions, or answer them
sooner, turn its check-up on or make it more frequent): an agent that tries is
refused and told to ask you.

**The supervisor** is an agent that wakes only for judgment calls: a question
with no recommended choice, or a session the rules could not keep moving. It
starts the first time it is needed, as **Autopilot supervisor** in an
**Autopilot** project that starts hidden in your sidebar (**Show hidden** lists
it, and you can unhide it like any project), on the **Supervisor model** you pick under **Advanced**: any agent, model and
effort from the new session's model picker (Claude Opus 5.6 at medium by
default). When its pick is at its usage limit it moves to the one you set in
**When it's at its limit**, then to Opus 5.6 at medium or GPT 6.2 Sol at high,
whichever has room. To read its chat and see why it did each thing, use **Open supervisor**
in Settings > Autopilot or in the Autopilot pill's menu (both show once it has
started). It keeps notes
(one running file, and one per session) that every wake reads first, so it
never starts from scratch, and it acts only through Ghostex: it answers a
question, tells a session how to carry on, reloads it, or leaves it for you
with a note. It never approves a prompt itself; the one card it answers is a
removal Claude flagged as dangerous that Autopilot handed it (with **Approve
dangerous commands after checking with supervisor model**), which Ghostex
approves or declines on its word.

How often it wakes: only when something needs it. Besides the judgment calls
above, **Supervisor check-up** under **Advanced** (every 10 minutes by default;
20 or 30 minutes, every hour, or Off) has Ghostex look for sessions that seem
stuck in ways its rules don't settle: still silent after an interrupt and a
reload, told to carry on but doing nothing, failing again and again, saying the
same thing in a loop, or waiting on something that isn't running. Only when it
finds one does it wake the supervisor to nudge or heal them (each session at
most twice an hour); a check-up that finds nothing wakes nothing and costs
nothing. Between wakes, once the supervisor's conversation reaches 120K tokens,
Ghostex compacts it (its notes keep what it knows), so it stays cheap to wake.

Which sessions: **Every session** (coordinators and threads included; the
projects and sessions you took out are listed under it, each with a switch to
put it back), only **Projects I pick** (their switches show on the page,
worktrees included), or only **Sessions I pick**. Each session's chat shows an **Autopilot** pill while
Autopilot is on (on the phone too): tap it to leave that session out (it reads
**Autopilot off**) or put it back. Right-click a project in the sidebar and use
**More > Autopilot** to take the project and its worktrees out, or put them
back. A session you stop yourself (Stop or Escape in its chat) is left alone for 30 minutes; an
agent interrupting it, such as a coordinator's `ghostex agents send --interrupt`, doesn't pause
Autopilot. Each kind of
action has an hourly limit per session, so nothing loops.

**Offline**: Ghostex checks that this computer can reach the internet and each
agent's API (Claude's, Codex's, or the proxy your environment sets), not with a
ping. While it can't, Autopilot sends nothing and wakes no supervisor, since
nothing could reach the agent: its pill reads **Offline: waiting for the
network**, and the log gets one line when the network goes and one when it is
back. It carries on within a few seconds of the network returning. Coordinators
work the same way: Ghostex holds its nudges and reports to them while offline
(`ghostex coordinator status` says so), and each coordinator whose threads were
working gets one line when it is back. Messages you or a coordinator send on
purpose still go out.

At the bottom of the page, **Summary** counts what it did since it went on and
**Log** lists every decision, newest first: the session, what it saw, what it
did, and when (kept 30 days).

CLI: `ghostex autopilot` (status and summary), `ghostex autopilot on|off`,
`ghostex autopilot log [--last <n>]`, `ghostex autopilot project <project-id>
on|off`, `ghostex autopilot session <project-id> <session-id> on|off`,
`ghostex autopilot read-only-plan on|off` (Let read-only threads leave plan
mode), `ghostex autopilot limit-resets on|off` (Use a limit reset when an
account hits its limit), `ghostex autopilot checkup off|10|20|30|60` (Supervisor check-up), and
`ghostex autopilot decide <project-id> <session-id> --answer <pick> | --message
<text> | --reload | --leave <note>` (what the supervisor runs).

## Beads view (was Kanban)

The Beads view (the view panel tab that used to be called Kanban) shows the
project's Beads issue tracker: every row or card is a bead in the project's
`.beads` workspace, read and changed through the `bd` CLI installed on the
computer that runs the project (Ghostex does not bundle it; the view's
**Install Beads** button installs it). On a new install the view is off: turn on
**Beads** in Settings > Extensions > Views, under Planning and automation
(`kanbanViewTabHidden`). Settings > Beads shows only while it is on. A project without a Beads workspace
shows a card with a fix prompt to hand an agent, which asks you before it
creates any Beads files; the card names the folder Ghostex looked in (a
project's Beads folder setting can point elsewhere). The header has a **Tree |
Board** switch, search, the sync status with **Pull** and **Push**, Refresh, and
**New bead**. In the panel's usual narrow width (under about 760px) the header
stays on one line: search is an icon until you press it (then the field takes the row,
  and its ✕ clears it), the sync status is a small button whose menu holds Pull
  and Push, and New bead is a **+** button.

- **Tree**: every bead sits under its epic, with the epic's
  progress ("2 of 5 done · 1 in progress · 1 blocked · 1 ready") and its done
  beads folded into one "N done" row; beads not in an epic come last. Beads
  waiting on a person (bd's `human` flag, `bd human`) are pinned on top under
  **Needs a decision**, with an **Answer** button. Each row shows the status,
  type, what it is waiting on, its defer or due date, labels, comments, the
  agent on it (a green dot while it works), the priority and, when the panel is
  wide, when it last changed (an epic's row shows only its priority); hovering
  shows the bead's id, **Claim** and a ⋯ menu.
- **Filters**: All, Needs a decision, Ready, In progress, Blocked and Deferred,
  with counts from bd's own answers (`bd ready`); a filter keeps the tree's
  shape. **Show done** lists done beads too; the sort is Priority or Last changed.
  In a narrow panel the filters scroll sideways and Show done and the sort sit
  behind the sort button next to them.
- **Details**: click a bead to open its details (✕ or Escape closes them). In a
  wide panel they sit beside the tree, and the line between the two drags to
  give either more room, and the width you drag to is kept for next time. In a
  narrow panel the details take the whole panel, with a ← back bar that names
  the epic, and New bead takes it too, closing with its ✕ or Cancel. The details have Close or
  Reopen, **Defer** (Tomorrow, Next week, Pick a date…, or On ice, which waits
  until you bring it back) and **Bring back**, the priority, labels, **Links**,
  its epic, who claimed it, who's on it with **Go to agent**,
  what blocks it and what it blocks, the description and comments, and a box to
  add a comment. Claim really claims the bead (`bd update <id> --claim`, which
  sets you as its assignee). **Links** holds the bead's external link (an issue
  or web page, `bd update <id> --external-ref <url>`) and its spec link
  (`--spec-id`); click a web link to open it, **Add link** or **Add spec** to
  set one, and its x to remove it. Beads keeps links, not files: there are no
  attachments. On a computer running an older Ghostex the links show read-only.
- **New bead**: title (leave it empty and Ghostex writes one from the
  description), description, type (Task, Bug, Feature, Chore, Epic), priority
  P0 to P4, an epic, labels (a child starts with its epic's labels; remove any
  you don't want) and **Blocked by**, the beads it waits on. An epic's **Add
  child** opens it with that epic chosen.
- **Board** (the default): the board you know from the Kanban, drawn in the same quiet style:
  lanes follow the statuses (Backlog, Todo, In Progress, Test, Review, Done),
  you drag cards between lanes, and the open card's Start work button sends it
  to work. In a project with a coordinator the button is **Send to coordinator** or **Start
  new session**, with an arrow beside it to pick the other way; picking a row
  sends the bead now and becomes that project's default (the tick marks it), kept
  on the computer that owns the project, so the desktop, the web page and the
  phone all use it. A project with no coordinator has a plain **Start new
  session** button. A new session starts at once (`ghostex board start-work
  <bead-id>`), is linked to the card and moves it to In Progress. **Send to
  coordinator** hands the bead to the project's main coordinator (`ghostex board
  start-work <bead-id> --coordinator --project-id <id>`); the card stays in its
  lane until the coordinator starts a session and links it, then moves to In
  Progress and shows that session. The card's right-click menu and **Create &
  Start** follow the same default. An agent started by hand links itself with
  `gx board associate <bead-id>`. On the Board, New bead also has the estimate
  and **Create & Start**. Opening a card shows **Blocked by** and
  **Blocks**; pick one under Add, search by title or ID and click to link; the x
  removes a link, and a link that would make cards wait on each other in a loop
  is refused. When the lanes do not fit, the board scrolls sideways (swipe,
  Shift+wheel, or drag the bar under the lanes). **Columns** adds the project's
  own lanes and has a **Show** switch for Backlog, Test and Review (Todo, In
  Progress and Done always show). A hidden lane still appears while a bead is in
  it, and the choice is saved in the project's Beads workspace, so every computer
  and clone sees the same Board (`bd config set custom.ghostex.board_hidden_columns
  test,review`; `bd config unset custom.ghostex.board_hidden_columns` shows them
  all again).
- **Sync**: the header says when the beads last synced from this computer
  ("Synced 4 min ago"); click it for the remote and the last push and pull.
  **Pull** brings in changes from your other computers (`bd dolt pull`), **Push**
  sends this computer's (`bd dolt push`). When a push doesn't go through because
  the remote has changes this computer doesn't have, a card says so with **Pull
  now**; then push again. A workspace with no remote shows no Pull or Push. A failed Pull or Push is recorded for troubleshooting.
- Everything an agent changes with `bd` shows up in the view on its own within
  a few seconds, and an open view that nothing changes costs nothing: Ghostex
  re-reads Beads only when the workspace changes.
- A project on another computer is read with that computer's `bd`. If that
  computer runs an older Ghostex, the view shows a card asking to update it
  and the Board still works.
- On the phone, **Beads** sits beside **Changes** in a session's long-press
  menu and the terminal's ⋯ menu, while the computer has Beads turned on. It shows the same tree with the filters
  (scroll them sideways), search, **Show done** (finished epics and their
  beads) and the sync pill (tap it for Pull and Push). Tap a bead to open it full screen: close, defer, claim, answer a
  decision, change its priority, labels and links, and comment. Its **Send to
  coordinator** or **Start new session** button works like the Board's, with the
  arrow opening the same two choices (it shows when the computer runs a Ghostex
  that has it). Links can be
  changed only when that computer runs a Ghostex that supports them; the
  phone needs Ghostex 11.5 or later on the computer, and a newer one when it
  connects over SSH.
- `ghostex board guide` teaches agents the same workflow from the command
  line with `bd`. Ask a coordinator to "work the ready beads with high priority"
  to have it pick beads and start workers.
- **Open in New Window** (the pop-out control at the top right of the view, or
  the tab's right-click menu) moves the board to a window of its own, for a
  second monitor; the panel shows a card with **Show Window** and **Bring
  Back**, and closing the window brings it back too.

Related settings: Settings > Beads (`beadsViewLayout`, `beadsCardStatusColors`,
`globalBeadsDisplayKey`, `globalBeadsDirectory`), Settings > Projects
(per-project ticket key and Beads directory overrides). Hotkey: Switch to Beads
(`switchKanbanView`).

## Automations

The sidebar All Automations page, for automations that belong to no project, is
a preview: it only says it is coming soon until you turn on All Automations in
Settings > Extensions > Staff picks or Beta (`allAutomationsEnabled`). The
Automate view schedules agent work per project: a name, an agent, a
prompt, a schedule (timer, once, interval, daily, weekly, cron with a
timezone, or an event), and an execution mode (local checkout, a fresh worktree with an
optional setup command, or an existing agent thread). On a new install the view is
off: turn on **Automate** in Settings > Extensions > Views, under Planning and
automation (`automateViewTabHidden`). An automation can also start its sessions on
a model and effort of its own (not in an existing thread), and **Report to**
picks who hears about its runs: Ghostex AI, the project's coordinator, a chat you
pick, or just you in the sidebar. Runs are listed with
status, transcript, and an archive action; a run must end with an
`AUTOMATION_RESULT: <status>` line.

- **Event triggers**: pick **Event** under Timing to run an automation when
  something happens instead of on a clock: **A session finishes a turn**, **A
  session needs input** (any session in this project, in any project, or one
  session you pick), **A linked PR changes** (checks fail or pass, a review or
  comment, a conflict, merged or closed, for PRs and merge requests linked to
  a session) or **A script or CI step fires it** (`ghostex automation-fire
  <automationId> --detail "build 812 failed"` on this computer). The run's
  prompt ends with what happened, naming each session or PR. Events that come
  together start one run that lists them all, a run never starts while the last
  one is still going, and **Wait between runs** (5 minutes by default) spaces
  them out. With the **Thread** execution mode it wakes a session you already
  have, such as a coordinator ("when any thread here finishes, check its work");
  that session and the automation's own runs never trigger it. A GBot routine
  takes the same trigger (`ghostex gbots routine add --schedule-json
  '{"kind":"event","event":"sessionFinished"}'`), at least 15 minutes apart. The
  list shows an event automation as Listening while it is on. Ask an agent "wake
  me when a PR in this project changes" and it sets one up with
  `ghostex automation-save`.

- **Unread runs**: a run that ends with findings, needs attention or failed,
  or was skipped, is unread (a run with no findings is not). An unread run
  has a small accent dot at the start of its row in Runs and Triage, and
  Triage lists unread runs first. On the Automations tab each automation
  shows "N unread"; click it to open Runs with only that automation's unread
  runs, and Mark all read at the top.
- **Clearing unread**: a run stops being unread when you open its session,
  mark it read (the bell button on the run's row when you point at it, or in
  its details on the right), use Mark all read, or archive it. Selecting
  a run in the list on its own does not mark it read.

- **Reminders**: an agent can remind itself to do something later with
  `ghostex reminder add "<message>" --in 2h` (or `--at "2026-12-10 09:00"`,
  `--at 09:00`, `--at "tomorrow 08:30"`). At that time the message arrives in
  that agent's own chat as a new message: a busy agent gets it when its turn
  ends, a sleeping session is woken, and a closed one is resumed on its own
  conversation. The Reminders tab of the Automate view lists them with who set
  each one and when it fires, with Cancel while it waits; the phone's
  Automations screen has the same tab. Ask an agent "remind yourself to check
  the release in an hour" and it sets one. `ghostex reminder list` and
  `ghostex reminder cancel R<n>` list and cancel them.

Everything is also scriptable: `ghostex automations --help` documents
`automation-save`, `automation-run-now`, `automation-fire`, `automation-set-enabled`,
`automation-state`, `automation-mark-run-read`, `automation-archive-run`,
`automation-cancel-reminder` and the `reminder` verbs.

## Bots (Hermes agents)

Bots switches the sidebar to your Hermes agents, one row per Hermes profile.
It is off by default: turn it on in Settings > Extensions, under Planning and
automation. The Bots card only appears on a computer where the Hermes CLI
(`hermes`) is installed, and with Bots off the sidebar looks and works as
before.

- **Switching lists**: the Hermes button is on the rail, the column of icons at
  the window's left edge. Click it to show your bots; it stays lit while they
  are showing, and clicking it again returns to your projects. Ghostex reopens
  whichever list you left open.
- **One row per profile**: the default profile shows as Hermes and every
  folder in `~/.hermes/profiles` under its own name. They are found
  automatically, and a profile you add in a terminal shows up the next time
  you open Bots.
- **New bot**: the New bot row at the end of the list makes a bot for you on
  the computer the list shows (a connected computer included). It asks for a
  name (lowercase letters and digits, plus `-` and `_` after the first, which
  is also the name `hermes -p` takes), an optional one-line description, and
  what to start from: a copy of the bot you have open (Hermes if none), which
  copies its settings, `SOUL.md` and skills but not its Discord or Telegram
  tokens, or Blank. Create runs `hermes profile create` there; if Hermes
  refuses (the name is taken or reserved) the dialog says why and stays open.
  The new bot appears in the list at once and is selected, so its Edit SOUL
  button is right there to give it a personality.
  A profile folder you already added as an ordinary project stays a project
  and gets no bot row. Bots never appear in the Projects list, belong to no
  Space, and can be dragged to reorder them among themselves.
- **The bot row**: a yellow letter tile and a dot for the bot's Hermes gateway,
  green while it runs and grey when it is stopped (it catches up within a
  minute). A bot is not a repository, so git stats and the worktree, pull
  request, history, browser, and terminal buttons are left off.
- **New sessions**: the row's **+** starts a new session with that bot, running
  `hermes -p <profile>` in the profile folder (`hermes -p default` for the
  default profile), in chat or terminal as your agent interface setting says. There is
  no agent, model, or terminal picker. A bot with no sessions shows a New
  Session row that does the same. A new session is titled after the bot until
  Hermes names it.
- **Sessions**: a bot's sessions sit under it in the usual Sessions and Parked
  sections, and take the usual session menu: park, rename, tag, sleep, and
  close. They open in chat like any Hermes session.
- **Edit SOUL and Edit config**: two buttons on every bot row that open that
  bot's own `SOUL.md` and `config.yaml` in the VS Code view. They always point at
  that bot's files and cannot be edited or removed. A bot on another computer
  has neither, and the browser build shows a message instead, since it has no
  VS Code view.
- **Actions and Open in**: Actions you pin to project rows (Settings >
  Actions) show on bot rows too. Right-click a bot for Open in, which opens the
  profile folder in any of your Open In targets (VS Code, Cursor, Finder, and
  so on).
- Hermes conversations you started outside Ghostex are listed under their bot
  in Quick Access > Sessions (see Sessions), and the Hermes Agent hooks cover
  every profile (see Agents, actions, and orchestration).

Setting: `botsHidden` (on by default, which keeps Bots hidden).

**Bot automations** is a second switch in Settings > Extensions, off by default
and available only while Bots is on. It adds an Automations row at the top of
the Bots sidebar that shows how many runs landed today; click it to open a feed
of every Hermes cron run in the view panel, and click it again to close the
feed. The feed has one `#channel` per cron job across every profile, plus
`#all` for every run at once; a job with no delivered run yet (paused, never
run, or silent every time) has no channel. To read several jobs together the
way a Discord channel does, click + New group under the groups and type a name:
the group shows every run of its jobs in time order. Right-click a job's
channel and choose Move to group to put it in one (a job sits in one group at
a time, listed under it), or Remove from group to take it out; right-click a
group to rename or delete it (its jobs go back to the list), and click its
arrow to collapse it. A group shows how many jobs it holds, and each group and
channel shows how many runs arrived since you last opened it; `#all` never
clears those counts. Job names come from Hermes, so a job's channel can't be
renamed.
Right-click `#all` to hide it, and right-click the Feeds title to show it
again; with it hidden the feed opens on the first channel. The grouping lives
in Ghostex only and changes nothing in Hermes or Discord. Each run is a message
showing the bot, the time and the job's output, newest at the bottom; runs that
stayed silent are left out, a run that failed is marked failed, and new runs
appear while the feed is open. The bot menu at the top narrows the channels and
`#all` to one bot. Newest activity lists the channels that ran most recently
first; Manual lets you drag channels into your own order within their section,
and new jobs land at the bottom. The feed remembers the bot, the sort, your
order, your groups, which groups are collapsed, whether `#all` is hidden and
what you have read. It is read-only and needs the Ghostex app, not the browser
build.

Setting: `botAutomationsHidden` (on by default, which keeps the feed hidden).

## GBots (beta, off by default)

GBots (beta) are your own team of bots, led by Ghostex AI. Each GBot
has a name, a role, standing instructions, an icon and a colour, and a memory
it keeps in every chat; its chats run on any agent you have turned on in
Settings > Agents (Claude Code, Codex, OpenCode, Pi, Copilot,
Antigravity, Kiro CLI, a custom agent and the rest, terminal or Native), and each
GBot can run on a different one. A GBot answers you in short, plain text, not in the
marked handover sections coordinators use. Turn
them on in Settings > Extensions, on the Staff picks or Beta tab (for a connected
computer, pick it at the top of that page first): they are off by
default, and turning them on asks for your approval (Touch
ID), so an agent can only ask. While GBots are off, nothing of
GBots shows, on your computer or the phone: no GBots button on the rail, no GBot
menu items, cards or Settings rows beyond the switch. Their chats sleep and
every `ghostex gbots` command stops; the bots and their memory stay for when
you turn them back on.

- **In the sidebar**: your GBots have their own space: press the ghost button on
  the rail (right-click the rail to pin it if it isn't there). Each GBot is one
  row, like a chat app: its face, its name, its last message and when it came,
  a blue count of unread replies and a dot while it waits for you; hover it for
  its role and next routine run. Pinned GBots stay on top, the rest are sorted
  by their latest message, and departments are small headings. Clicking a GBot
  opens its main chat (one ongoing conversation); its other chats fold under it
  behind the count on its row (a chat Ghostex AI opened says "Chief").
  Right-click a GBot for New Chat, Call, Pin, Pause, Clear Chat (closes the main
  chat and starts a fresh one; its memory stays), Change Face…, GBot Settings…,
  Memory…, Department…, Computer… and Remove GBot…; press + at the top of the
  space for New GBot…. A paused GBot opens no chats and runs no routines. On the
  phone, GBots have a list of their own: open the menu at the top right of the
  Sessions list and tap GBots (Sessions there goes back). Long-press a GBot for
  the same choices, and tap + for New GBot. A GBot's folder never
  shows as a project. From a terminal: `ghostex gbots pin|unpin|pause|resume
  <bot>`, `ghostex gbots main <bot>` and `ghostex gbots clear-main <bot>`.
- **On your main computer**: every GBot lives and runs on one computer, your
  main computer (Settings > Sync > Main computer; with one computer it is that
  one). With several computers, the GBots space's header shows "On <computer>"
  (click it to pick another), every computer and the phone list the same GBots,
  and New GBot on any of them makes the GBot on the main computer. Workers a
  GBot starts can still run on any computer you allow. With several computers
  and no main computer yet, a card asks you to pick one and suggests the one with
  the most GBots. When GBots live on another computer (or you pick a new main
  computer), a card offers Move N GBots, Choose GBots… or Not now: each GBot
  finishes the reply it is giving (up to 10 minutes), its routines pause so none
  runs twice, then its instructions, memory, files, routines, day watch, API
  keys and change history move; a name already taken there gets a number ("Nova
  2"). Its old chats close on the computer it left, which keeps its old folder
  aside. If that computer is off, the move waits and goes on when it is back.
  From a terminal: `ghostex gbots main-computer` (which computer, the GBots on
  each), `--use <computer>`, `move [--from <computer>] [--bots <names>]` and
  `cancel`.
- **Its face**: a GBot wears a ghost in its colour (eyes, happy, wink, specs or
  cheek), an emoji, or your own picture. Pick it in GBot Settings > Profile >
  Face (Choose Picture… takes a PNG, JPEG or WebP and shrinks it), or run
  `ghostex gbots face <bot> ghost:happy` or `emoji:🦊`.
- **GBot Settings**: its own window, opened from the GBot's row (GBot
  Settings…): Profile (name, role, description, icon, colour and face, the agent and
  model it runs on, how much it may do without asking), Instructions,
  Department, Memory, Routines, Computer and Bot API, each described below. A
  new GBot starts at Ask first; a Codex GBot starts at Full permissions, because Codex's
  sandbox below Full permissions can't reach Ghostex. Only Codex at Full permissions is
  kept out of your secret folders. Only you can let a GBot do more, and moving a GBot to
  another agent starts it again at that agent's own level, with the agent's default model.
  Allow edits edits without asking only on Claude Code and Codex; elsewhere the agent may
  still ask. Full permissions stops an agent asking only where Ghostex has a switch for it;
  an agent whose command in Settings > Agents already runs without asking can only run a
  GBot at Full permissions. Claude (cloud) can't run a GBot, and on Windows a GBot runs only
  on agents whose screen Ghostex can read (Claude Code, Codex, OpenCode, Pi,
  Copilot, Antigravity, Grok Build, Hermes and a few more). On an agent whose screen Ghostex
  can't read (Amp, Kiro, custom agents and others), a GBot chat's first message, and any
  message that would be the first after the agent starts again or that finds it not running
  (or another program in front of it), waits in a card in the chat box: start the agent again
  if needed (Full Reload, or Sleep and Wake), then press Start once it is ready. Ghostex types it once the agent has been running
  for a few seconds. Every GBot starts with a brief containing its name,
  instructions and memory. Turning off Computer use takes the screen tools away from Claude
  Code and Codex only; on other agents it asks the GBot not to use them.
- **Adding a GBot**: press + at the top of the GBots space (pick a starter under
  Start from, or Blank), ask Ghostex AI for one, or run
  `ghostex gbots create --name <name> --title <role>` (add `--soul-file
  <file>` for its instructions, `--agent <id>` for what it runs on, `--icon`
  and `--color` for its look). From a terminal, Ghostex asks for your
  approval first (Ghostex AI adds one on its own, see Handing it work).
  Only you and Ghostex AI can add, change or remove GBots; a department's
  lead may change only its members' instructions, and other agents are refused.
  A GBot added from New GBot says hello in its main chat, which opens.
- **Chatting with it**: `ghostex gbots new-chat <bot>` opens a chat (add
  `--task "<text>"` to hand it something to do). A GBot can have several chats
  at once, all sharing its instructions and memory; `ghostex gbots chats <bot>`
  lists them and who opened them, and `ghostex gbots close-chat <chat>` closes
  one (Ghostex AI can close only the chats it opened).
- **Its desk**: every chat of a GBot shows its desk at the top: a strip with its
  face, what it is doing now (working on which chat, waiting on you, idle or
  paused), its next routine run and counts of its open work, routines and memory
  notes. Click the strip (tap it on the phone) to open the whole desk: its role,
  the work handed to it that has no report yet and its problems, its routines with
  their next and last run, what it did lately (its daily log), its newest memory
  notes and topics, and its newest files (click one to open it; Open folder opens
  its folder). From a terminal: `ghostex gbots desk <bot>` (inside a GBot's own
  chat, `ghostex gbots desk`).
- **Its folder**: each GBot has a folder holding its instructions (`SOUL.md`),
  its memory (`MEMORY.md` and `memory/`) and its working files (`files/`);
  `ghostex gbots show <bot>` says where. When Claude Code starts in the
  GBot's own folder, it reads the playbook and brief from `CLAUDE.md` without
  asking to run shell commands. Other agents can load them with
  `ghostex gbots guide` and `ghostex gbots brief`. To see the brief, run
  `ghostex gbots brief --bot <bot>`. Change its instructions with
  `ghostex gbots edit <bot> --soul-file <file>`: editing `SOUL.md` itself
  changes nothing, and `show` points such an edit out.
- **Its memory**: a GBot keeps dated notes in `MEMORY.md` (`ghostex gbots
  memory add "<note>"`, with `--until <date>` for something that stops being
  true), longer detail in topic notes it reads when needed (`--topic <name>`),
  and Ghostex writes a daily log of what it did. Up to 200 lines and 24 KB of
  `MEMORY.md` load at the start of every chat; when it fills up, the oldest
  notes move to `memory/archive.md`. Right-click the GBot and choose Memory…
  (or open the Memory tab of GBot Settings) to see what loads with a gauge
  (amber when nearly full), edit `MEMORY.md` (the save is refused if the GBot
  wrote to it meanwhile), show a topic in Finder, read the daily log and undo
  the newest change. On the phone the tab is read-only with Undo. From a
  terminal: `ghostex gbots memory show|add|forget|edit|undo|journal|topics|topic|log
  --bot <bot>`. Keys and passwords in a note are replaced with «redacted».
- **Saves memory on its own**: you don't have to tell a GBot to remember. A few
  minutes after it finishes some work (and nobody has written to it since),
  Ghostex reads the conversation with your Background model (Settings >
  Background model) and keeps up to three notes worth remembering: your preferences,
  decisions and open loops. They show under Changes in the Memory tab marked
  "(auto)", and Undo or `memory forget` removes one. When work reaches a GBot
  (a task handed to it, a routine run, a new chat with a task), its message
  ends with a line naming the topic notes and archived notes that match it.
  Turn both off per GBot with the Saves memory on its own switch at the top of
  its Memory tab (on the phone too) or `ghostex gbots edit <bot> --auto-memory
  off`; with the Background model off, or its GBot memory switch off, nothing is
  saved on its own.
- **Preferences every GBot reads**: the shared memory, at the bottom of any
  GBot's Memory tab under Shared by all GBots (Edit, then Save), or `ghostex
  gbots prefs set --text "<how you like things>"` (you and Ghostex AI only), puts
  up to 100 lines in every GBot's brief; open chats are told to read it again.
- **Routines**: ask a GBot in its chat for something on a schedule ("every
  weekday at 8, check my inbox folder") and it sets a routine: each run is a
  chat of that GBot, and a "Routine set" card in its chat shows the schedule in
  words and the next run, with Pause, Edit and Undo. A routine can check first,
  with no model (new Gmail, a calendar event coming up, a web page, a folder, a
  command), and runs only when that check sees something new, so a quiet day
  costs nothing. Runs come at least 15 minutes apart, 24 a day at most; a run
  missed while Ghostex was closed is caught up only if it is less than 12 hours
  late, and a failing check backs off up to 4 hours. A routine can also tell
  Ghostex AI when it finds something, or hand what it finds to Ghostex
  AI to tell you with a notification (`--deliver brief`). The Routines tab
  of GBot Settings (on the phone too) lists them with Pause, Resume, Run now and Remove; Edit on the
  card opens the Automate view. A command check a GBot sets waits paused until
  you turn it on. From a terminal: `ghostex gbots routine
  list|add|edit|pause|resume|remove|run-now --bot <bot>`.
- **Keep an eye on my day**: with Gmail or Google Calendar connected in
  Settings > Connectors, ask Ghostex AI to keep an eye on your day (it
  also offers once, when they are connected). It adds a GBot, Day Watcher,
  that only reads your mail and calendar (Ghostex refuses anything it tries to
  send, reply to, accept, create or change) with two routines: a daily brief at
  08:00 (Needs you, Your day, Important emails, Routines) and a watch every 15
  minutes from 07:00 to 21:45 that tells you when a meeting is about to start
  or important mail comes in. Both land in Ghostex AI's chat with a
  notification and a phone push; a quiet watch costs nothing. Ask Ghostex
  AI for another time or to stop, pause a routine or Day Watcher in its GBot
  Settings, or remove it. From a terminal: `ghostex gbots day-watch
  [status]|on [--brief-time HH:MM]|off`.
- **Starting work in a folder**: ask a GBot to make a project in a folder and
  set up a coordinator for it, and it adds the folder as a project (creating
  the folder if needed) and starts the coordinator there, so it shows in your
  sidebar and in `ghostex coordinator list`. A GBot's own folder holds only its
  chats: a coordinator, thread or session can never start there, so a GBot (or
  you) passes `--path <folder>` or `--project-id <id>` to `ghostex coordinator
  create`, `coordinator start-thread` or `agents create`.
- **Its computer**: give a GBot a computer of its own in the Computer tab of
  GBot Settings (right-click the GBot, Computer…): one of your connected
  computers (Settings > Devices, with Agent access on) or one of your Cloud
  Boxes. The chats you, Ghostex AI and other GBots open with it then run
  there (chats already open stay where they are), and its row shows that
  computer's name. On a connected computer its chats work in `~/GBots/<name>`
  there, still read its instructions and keep its memory on this computer, and
  show under its row while that computer is connected. On a Cloud Box each chat
  gets its own worktree of the box's project and carries its instructions with
  it; a chat Ghostex AI or another GBot starts there asks for your approval
  first, since the box gets your agent logins and the GBot's instructions and
  memory, and runs and bills while it works. Use the screen and apps
  lets it drive apps on that computer in the background. It shows only
  when that computer is a Mac (elsewhere the tab says it needs a Mac). Off,
  its chats start without those tools (a Codex GBot at Full permissions can still run
  their command-line tools from a shell). Its folder, memory and routine runs
  stay on this computer. Only you give a GBot a computer, a new folder there or
  computer use, from Ghostex on your computer; the phone's
  Computer tab shows where it works and can give it this computer back. From a
  terminal: `ghostex gbots computer <bot>` shows where it works and what it
  could have, and `ghostex gbots computer <bot> --use this` brings it back.
- **Calling it**: right-click a GBot and choose Call (on the phone, long-press
  it) to talk to it out loud through the Voice agent; on one of its chats, the
  Voice menu (the arrow beside the work area header's headset, or Voice Call in the
  header's ⋯ menu) offers Call <GBot> (on the phone,
  the chat's ⋯ menu). It answers as itself in its own voice and passes what you
  say to its chat, so the call's messages are in that chat (your standing chat
  with it, or the chat you called from) and the call is in its daily log. While
  it works it says what it is doing; when its chat waits on a question or a
  permission prompt it asks you out loud and answers with what you choose. A
  Ghostex approval card it can only ask for: approve it on your computer or
  phone, since a spoken yes never approves it. Pick its voice in
  the Profile tab of GBot Settings (or `ghostex gbots voice <bot> <voice>`);
  without one it uses the Voice agent's voice. A call with a GBot stays with
  it (no All sessions); calls need the Voice agent on with its key, and reach
  GBots whose chats run on this computer. While GBots are off there is no Call
  anywhere.
- **Removing it**: `ghostex gbots remove <bot>` closes its chats, removes it
  and moves its folder, memory included, to the Trash.
- **Departments**: group GBots under a name, like Research or Writing. Every
  GBot in a department follows its shared instructions under its own, and a
  department can have one lead, marked with a small crown, who hands the
  others work and may change their instructions (nothing else). In the GBots space a
  department is a small heading that folds its bots; right-click
  it for Department Settings… or Remove Department (it asks "Are you sure?" in
  its row; its GBots stay, in no department). Set a GBot's department, whether it leads, and the department's
  name and shared instructions in the Department tab of GBot Settings (on the
  phone too), where you can also add a new department; its Remove Department
  button also asks "Are you sure?" in its place on the computer. Only you and Ghostex
  AI change departments. From a terminal: `ghostex gbots department
  list|show|create|edit|set-lead|remove`, and `ghostex gbots edit <bot>
  --department <name>|none [--lead]` to move a GBot.
- **Handing it work**: Ghostex AI hands work to the right GBot on its own,
  and adds one when no GBot fits, telling you in a "GBot added" card in its
  chat with Undo (Undo removes the bot and closes its chats; it is refused once
  the bot was changed since). To have it ask you before each add instead, turn
  off Settings > Agents > Ghostex AI may add GBots on its own. Ghostex
  AI and a department's lead hand a GBot work with `ghostex gbots ask <bot>
  --task "<brief>"` (Ghostex AI gives a department with a lead its work
  through the lead); any other GBot or coordinator may only ask it a question
  (`--consult`). The answer comes back to the sender's chat when the GBot
  finishes, headed "Researcher reports on A12"; a report that falls short goes
  back with `ghostex gbots ask --rework A12 --task "<what is missing>"`, twice
  at most. `ghostex gbots assignments` lists the work handed out, `ghostex gbots
  changes` what was added or changed, and `ghostex gbots undo <change>` undoes
  an add or a change.
- **When a GBot gets stuck**: Ghostex watches the GBot chats nobody is
  following (ones you opened, routine runs, ones Ghostex AI opened) and
  tells Ghostex AI in its chat when one can't start (Ghostex tries a plain
  start failure once more first), stops and can't be restarted, shows no new
  output for 20 minutes, or a routine run fails. Ghostex AI can restart it
  where it stopped (twice at most) or send it a new message, and tells you in
  two lines when only you can fix it, such as a sign-in or a missing key. A
  GBot opened by anyone but you that waits on a question or an approval goes
  to Ghostex AI too: Ghostex AI may answer it for the GBots it added
  (never a push, a deletion, a publish or spending money you didn't ask for),
  and otherwise tells you where to answer; a sign-in always comes to you. A
  GBot can also raise a flag itself (`ghostex gbots flag "<what it needs>"`).
  A chat that keeps hitting problems (more than 5 in an hour, or 3 waits) stops
  being reported for an hour and you get one notification. From a terminal:
  `ghostex gbots problem list|retry|rebrief|close`.
- **Team files**: share a team of GBots with another Ghostex, or keep a copy,
  as one JSON file. Right-click the top of the GBots space (or its +) and choose Export
  Team… (the whole team, a department, or one GBot as a preset; tick Include
  starter notes to add each GBot's memory and topic notes), then Save… or Copy;
  on the phone, long-press + in the GBots list and choose Export Team to share the
  file. A team file holds each GBot's name, role, description, look,
  instructions and department, the departments' shared instructions and leads,
  and the GBots' routines. It never holds chat history, the agent or model a
  GBot runs on, approval levels, computers, keys or sign-ins, and anything that
  looks like a password or key is replaced with «redacted» (the export says
  how many). Import Team… (or Import Team on the phone) shows what a file adds
  before anything is added: names already taken get " 2", routines arrive
  paused until you resume them, and imported GBots start at the approval level
  every new GBot starts at (Ask first; Codex GBots at Full permissions). Importing asks for
  your approval, like adding a GBot; afterwards Undo Import removes the whole
  import, unless one of its GBots was changed since. From a terminal: `ghostex
  gbots team export [--department <name> | --preset <bot>] [--notes] [--out
  <file>]` and `ghostex gbots team import <file> [--dry-run]`.
- **Presets**: New GBot can start from a preset (Researcher, Writer, Planner,
  Code reviewer, Note keeper, and the ones you keep): pick one under Start from
  to fill the name, role and instructions, then change what you like. Keep a
  GBot as a preset from Export Team… > One GBot > Keep as Preset, or open a
  `.gbots-preset.json` file with Import Team…. From a terminal: `ghostex gbots
  preset list|show|import|save|export|remove` and `ghostex gbots create
  --preset <preset> --name <name>`.
- **Bot API**: let an app or script on your computer message a GBot and get
  its reply. In the GBot's settings (its row's GBot Settings…), open Bot API and
  turn on "Apps may message <name>": it then shows the
  GBot's key once, inside a `curl` command to paste (Copy command, Copy key).
  Ghostex keeps only the key's fingerprint, so copy it then; New key makes
  another and the old one stops working, and turning it off stops the key at
  once. Only you can turn it on, make a key or turn it off (agents, Ghostex
  AI included, can't), and each change goes into the activity log. An app
  sends `POST /hooks/gbots/bots/<id>/messages` with `{"message": "…"}` and
  `Authorization: Bearer <key>`, and gets the GBot's reply (`"wait"` up to 300
  seconds; a longer answer comes back as "working" with an address to ask
  again; add `"chat": "new"` for a fresh chat). `POST
  /hooks/gbots/bots/<id>/routines/<routine id>/run` starts one of the GBot's
  routines. It is reachable only from your computer itself and from devices
  that already reach it over SSH (a paired phone, another computer of yours):
  Ghostex opens no port for it. The Bot API is for GBots on Claude Code or
  Codex. Messages from apps land in the GBot's chats titled "API · …", marked
  as coming from outside. Those chats start in their own folder, are kept out
  of your secret folders and Ghostex's own files (Codex can read the rest of
  the disk but write only its own folder, and never asks; Claude asks first as
  at Ask), never save to the GBot's memory, and read its memory and your shared
  preferences only when you turn on "Apps may read <name>'s memory" (it asks
  for your approval). Only you, from Ghostex on your computer or phone, answer
  what they wait on or send them anything. A key makes up to 10 calls a minute,
  200 messages and 20 new chats a day, keeps at most 3 chats open (a new one
  closes the oldest that isn't working) and opens at most one a minute; a
  message is at most 48,000 characters. On the phone: GBot Settings > API. From
  a terminal: `ghostex gbots api [status] <bot>`, `api on <bot> [--label <who
  uses it>]`, `api new-key <bot>`, `api off <bot>`, `api share-memory <bot>
  on|off`.

The previous GBots, which downloaded a separate runtime and showed its bots in
the Bots space, is gone, and its bots and their chats were not carried over.
On the first start after the update, each computer stops its background
server, removes those bots and their chats from the sidebar, deletes its
download (about 50 MB) and moves its old folder, with each bot's instructions
and notes, to the Trash as "GBots (previous)". The Bots space now shows Hermes
bots only.

Settings: `gbotsEnabled` (off by default), `gbotsChiefAddsOnItsOwn` (on by
default). CLI: `ghostex gbots list`, `show`, `create`, `edit`, `remove`,
`chats`, `new-chat`, `close-chat`, `brief`, `memory`, `prefs`, `routine`,
`day-watch`, `ask`, `assignments`, `changes`, `undo`, `flag`, `problem`,
`department`, `team`, `preset`, `computer`, `api`.

## Grok Bot (drive your agents from xAI's Grok Bot)

Grok Bot is xAI's assistant app (not Ghostex's own GBots). A "Ghostex" bot in
Grok Bot can drive your Ghostex agents from your phone or desktop: say what
your agents are doing, hand new work to a coordinator, message one agent, and
pass on your answers. It works by running the `ghostex` command on your
computer through the Grok Bot desktop app. Your agents reach you back through
the bot: Ghostex sends their notes to a webhook routine on the bot.
If `ghostex grokbot` is an unknown command, update Ghostex.

It's a built-in extension, Grok Bot Integration, on by default. Its switch is at
the top of Settings > Grok Bot (right below Computer Use) and on Settings >
Extensions. Off, Ghostex sends nothing to Grok Bot, refuses connect, test and
notes, agents are no longer told about it, and `ghostex grokbot brief` tells
the bot it's off; the saved connection is kept. Off pauses notes only: the
bot can still run `ghostex` commands on this computer through the Grok Bot
desktop app until you set Execution on this computer to Never allow in Grok
Bot (Settings > Computer).

Connect the two in Settings > Grok Bot, no terminal needed. Its checklist
ticks each step off as Ghostex sees it happen:

1. Grok Bot desktop app: install it from x.ai/bot on the computer that runs
   Ghostex, sign in, and leave it running (the computer has to be on and
   awake). On a Mac, Ghostex finds it by itself; elsewhere, click It's
   installed.
2. Add the Ghostex bot: click Add the Ghostex bot to Grok Bot, which opens
   the ready-made bot at https://grok-bot.directory/bots/ghostex, and add it.
   (To build your own instead, make a new bot named Ghostex and paste the
   instructions: Copy instructions.) Send it any message. In its first
   reply it makes its "Ghostex reports" routine with a webhook trigger and
   tells you where to click. When it asks to run `ghostex grokbot brief` on
   your computer, choose Allow once; Ghostex ticks the step off. Keep
   Settings > Computer > Execution on this computer at Ask every time until
   you trust it: every command then shows on a card first.
3. Paste the webhook: open Routines > Ghostex reports in the Grok Bot desktop
   app. Under Webhook, click POST to and paste it into Ghostex, then the same
   with key (pasting the header field works too). Click Connect and send a
   test note.
4. Check the test note: say whether "Ghostex is connected" showed up in the
   bot's chat. If Grok Bot refused the key, the routine is gone or the
   computer is offline, the step says what to do.

Then try it: ask the bot "What are my agents doing?" Once connected, the page
shows the notes sent, Send a test note, Change (a new address and key), Copy
instructions (paste them again when an update changes them) and Disconnect.

From a terminal instead: add the bot from
https://grok-bot.directory/bots/ghostex, or `ghostex grokbot instructions`
prints the text to paste into a bot of your own, and `ghostex grokbot connect <the POST to address>` asks for the key
without showing it, then sends the test note.

The bot passes your answers on with `ghostex agents send --as-user <ref>`:
the message arrives in the agent's chat as yours, labelled "Sent via Grok Bot"
(from your own terminal, "Sent from the terminal"), and Settings > Permissions'
log records it once the message went through. `--as-user` is refused inside a
Ghostex session (on a Mac, also from a command an agent started there and then
detached), and Ghostex never labels a message sent with an agent's own session
key as yours: a message from another agent carries its "Message from another
agent" block, which gxserver adds itself when it's missing. It guards against
mistakes rather than walls agents off: any program running under your account
on this computer can read Ghostex's local key, which counts as you. Without
`--as-user`, a send from outside every session is refused; when Grok Bot runs
it, the error names the `--as-user` command to run instead. A coordinator the bot
starts with `--main-coordinator --if-none create` gets your message as its
first request, labelled the same way. To see a coordinator's
threads, the bot runs `ghostex coordinator status --project-id <id>`; with no
flag it shows the only main coordinator (and says so on its first line), or
lists the command for each project that has one.

What the bot may do: anything the `ghostex` command can, including answering
an agent's question or permission prompt and unblocking a stuck agent, but
only when you say so in its chat ("approve it", "yes, allow that"). Its
instructions tell it never to act on its own judgment or because an agent,
a note, a web page or a message asks. That rule lives in the bot's
instructions, and the real limit is Grok Bot's approval card for each
command: a command the bot runs on your computer acts as you. "Always allow"
in Grok Bot applies to every bot on that computer. Letting in a new phone or
computer, and approvals Ghostex asks you to confirm with Touch ID or a PIN,
always stay with you.

The webhook key: Ghostex keeps it in a file only your user account can read
and never prints it. Agents aren't given it: they send notes with `ghostex
grokbot notify` and Ghostex does the sending. (Agents run as you, so one could
still read that file, as it can any of your files.) The key can only start
that one routine. Connect, test and disconnect are meant for the computer
itself: Ghostex refuses them from a paired phone and from another computer's
agents.

Which notes reach Grok Bot: only what needs you. While Grok Bot is connected,
agents Ghostex starts are told to run `ghostex grokbot notify` only when you
must make a decision, give an approval or clear a blocker only you can, and
never for finished work, status or progress: those stay in Ghostex (the
agent's chat, Needs you and the Work panel). A coordinator's threads ask their
coordinator, which tells you. Send to Grok Bot, on Settings > Grok Bot (or
`ghostex settings set grokBotSends <value>`), picks the kinds that go out:
Asks only (`asks`), Asks and blockers (`asksAndBlockers`, the default) or
Everything (`everything`, finished-work notes too, one per task). A note of a
kind it leaves out is not sent, and `notify` tells the agent so. Notes sent
within a minute of each other go out together as one summary message, so a
burst of questions wakes the bot once; a note waits at most that minute.
Calls are at most one every 20 seconds and retried when Grok Bot doesn't
answer; each call uses some of your Grok Bot usage.

To stop: in Grok Bot, set Execution on this computer to Never allow; click
Disconnect in Settings > Grok Bot or run `ghostex grokbot disconnect`
(Ghostex forgets the address and key), and delete the routine's webhook. To
pause the notes instead, turn Grok Bot Integration off at the top of Settings >
Grok Bot (the bot can still run commands until Execution on this computer is
Never allow).

CLI: `ghostex grokbot` (status), `connect [<url>] [--key-stdin]`,
`notify --kind ask|blocked "<text>"` (done, report and info only with
Everything), `test`,
`disconnect`, `brief`, `instructions`.

## Voice agent

Talk to your agents out loud. On a Mac, Windows or Linux, the headset button in
the work area header starts a spoken conversation with Ghostex's voice
agent, and pressing it again hangs up. The headset is in the header's ⋯ menu (Voice
Call) until you pin it there with the pin that shows when you point at
the row; pinned, it sits left of the Start, Open and Commit buttons, and right-clicking
it opens its menu with Unpin from header last. Voice Call in ⋯ opens the same choices
as the headset's arrow. A call that is open keeps the headset in the header until it
ends. Option+Ctrl+V (Ctrl+Alt+Shift+V on Windows
and Linux) starts and ends a call from anywhere in the window. Ask what your sessions are doing or
which ones are waiting on you, have it read you the last messages of a session,
tell it to send a prompt to a session (it sends right away and says what it
sent, but for anything risky or destructive, like deleting files or removing a
project, it reads the prompt back and sends only after you say yes), answer a question card or approve or deny a permission prompt, start
a new agent in a project you name, or start a coordinator there ("start a coordinator in
Ghostex to work through the Discord requests": what you said becomes its first message).
Say "stop the Discord one" and it stops that session's running turn at once, like the
chat's Stop button (the session stays open); when your words could mean another session
too, it asks first and shows a card with Stop and Cancel. It cannot close a session. Say "draft it" or "let me check it first"
and it puts the message in that session's chat box without sending it: edit it
and press Enter yourself, or say "send it" and it sends the draft as it is now,
your edits included (if you already had unsent text there, it asks whether to
add to it or replace it). To send an agent a screenshot, copy the image to the
clipboard on your computer and ask the voice agent to include it: it tells the
agent to read the image from the clipboard (this works only for agents on that
computer, not on a remote machine). Name sessions and projects the way you
would say them ("the sidebar one"), or say "this one" for the session you are
looking at; it asks when two match. When it reads messages it can tell you
when they were sent ("he replied five minutes ago"). Whatever session
it talks about (reading its messages, a question it asks, a draft) is shown in
the app: the sidebar selects it and the work area opens it, switching project
or Space when needed, but not while you are typing, so it never pulls you away
mid-sentence. Say "show me the sidebar one" to switch to a session yourself,
even while typing. It sees a coordinator's threads as part of that
coordinator: asked what is going on, it reads the coordinator (like Main
Coordinator) and reads a thread only when you ask for it ("what's the Windows
popup thread doing"). It also sees the sessions on the other computers you are
connected to (Settings > Devices > Computers this machine connects to), named with their computer
("Sidebar fix on Omarchy"): it can read them, send them prompts, answer their
question cards and approvals, stop them, show them and start agents and
coordinators in that computer's projects. Drafting into a chat on another
computer and answering Ghostex forms there are not available; it says so. A
computer whose Agent access is off (in Settings > Devices > Computers this machine connects to, on
either computer) stays out of reach, and the agent tells you why. A call
about all your sessions reads them when it starts (up to 25, waiting ones
first, each with its title, project, computer and state, a coordinator's
threads counted under it; it looks up the rest when you ask), and its opening
line waits at most 3 seconds for that list. Usually the list is there first,
so after the opening line you can give it an instruction right away. When
reading takes longer (a connected computer slow to answer), the opening line
comes without it and the agent gets the list a moment later, silently; until
then it knows your sessions only by looking them up. It keeps that list
current during the call (sessions that open, close or are renamed, changed
states, and how many threads a coordinator runs) without saying anything
about it. What a waiting session asks isn't in that list; the agent reads it
when you ask. A connected computer that can't be read is named in the list
as out of reach (up to three such computers, as far as the sessions leave
room; past that the list only counts them, and a full list may only count
them or leave the note out), and its sessions are not taken for closed. The
sessions always come first: such notes never push one out of the list. It answers the point
without preamble or filler and doesn't end with offers like "Want the
details?". Its short opening line says it can approve or deny what a session
waits on. While the
conversation is open it tells you when a session finishes its turn or starts
waiting on a question or an approval, but not about a coordinator's threads
on this computer (their approvals included; a call about the coordinator still
hears those). On a connected computer it can't tell threads from sessions: it
lists a coordinator's threads there as sessions of their own and tells you
about them like any session, approvals included. A
session that finished its turn counts as waiting on a question only for the
questions that turn asked: open questions from earlier turns, after you
moved the session on, leave it idle (the sidebar's pink dot still shows them,
and the agent mentions them when you ask about open questions). The conversation keeps going while you
switch projects and chats. A small panel under the header shows what it is
doing, live captions of both sides and the tools it runs, with a microphone
button (mutes you), a speaker button (mutes the agent's voice for this call: its
captions keep coming, and unmuting speaks from its next reply), a small talk
button and Hang up; hover a button to see what a click does. While the agent
speaks, a Stop talking pill
shows above the buttons (talking over it also stops it in a Regular call). Drag the panel by its top
bar to put it anywhere in the window (it stays there until you quit Ghostex),
and drag any of its edges or corners to make it bigger or smaller (Ghostex
remembers the size). The captions keep scrolling to the newest line; scroll up
to read back the conversation, and the down-arrow button at the bottom right
takes you back to the newest line. You can select and copy the captions, and
type to the agent in the text box under them: Enter sends what you typed as
your turn (it stops a reply being spoken, and Mute stays as it is), Shift+Enter
starts a new line. Click the voice name ("Grok ·
Lux") to pick another voice: the list opens on the voice you use now. Grok switches right away when it can, and GPT
Realtime keeps a call's voice once it has spoken, so the new voice starts with
your next conversation (the panel says which). The small speed button right of
the voice name ("1×") opens a menu of speeds (1×, 1.2×, 1.4×, 1.6×, 1.8×, 2×)
that make it talk faster without changing its pitch, at once, even
mid-sentence. Calls come in two modes, chosen in Settings > Voice Agent > Call
mode or with the gear beside the speed button. Regular (the default) is
hands-free: the agent listens all call and you can talk over it; on Grok you
pay for the whole time the call is connected, quiet and muted time included
(about $0.08 a minute). Push-to-talk listens only while you hold the talk
button (the waveform right of Mute): pressing it while the agent speaks stops
it, and letting go sends what you said; a quick tap sends nothing and says
"Hold to talk, then let go to send". You can also hold Space while you aren't
typing anywhere (the panel shows a Space key when it works), or hold the
"Hold to Talk" hotkey, which works even while you type in a chat or a terminal
(no key is set; give it one in Settings > Hotkeys). If the window loses focus
while you hold Space, what you said so far is sent. On Grok push-to-talk
calls you pay only for the audio you send and the agent's replies. GPT
Realtime bills only audio in both modes. A change applies to your next call;
Regular stays the default. The agent answers: When I say a turn word (Settings > Voice Agent,
right under Call mode, the default, shown only while the call mode is Regular; When I pause
answers as soon as you stop) makes a Regular call wait for you: the agent answers only once what you said ends
with one of the turn words of the call's language, and that word is taken off the caption. English
defaults to "reply", "over" and "go ahead", German to "fertig" and "antworte", and every other language
uses the English ones until you set your own under Turn words (right under The agent answers,
shown only while the call mode is Regular and When I say a turn word is picked, so pick both to
find it). Anything it would have
started to say by itself is dropped. The
language a call speaks is Language (Settings > Voice Agent): English by default, Same as the
calling device, which is the language of the phone or computer that places the call (English when
that device sends no language or one the agent does not offer), or one fixed
language. Each call opens with a short spoken
introduction; only in a Regular call with When I say a turn word picked does it also name the
turn words. Push-to-talk, typed turns and recorded turns are unchanged: each is answered
without a turn word. Pick When I pause (on the phone, turn the switch off) to have the agent
answer as soon as you stop talking. Mute turns your microphone off; in a push-to-talk
call it also locks the talk button ("Unmute to talk"), and in a muted Regular
call holding the talk button, Space or the hotkey unmutes you for as long as
you hold. It hangs up by itself after 5 minutes with nobody talking.

A call can also be about just one session. Click the small arrow on the
headset button (or Voice Call in the header's ⋯ menu) and pick "This session: <title>" (the session you are looking
at), or press the "Session: Voice Call" hotkey (no key is set; give it
one in Settings > Hotkeys). The agent starts by saying where that session
stands, tells you when it finishes its turn with the gist of its reply in a
sentence or two, and mentions no other sessions; asked about another one, it
says "This call is about <title> only. Say "all sessions" or press All sessions
to talk about the others." It can send that session prompts, draft in its chat
box and answer its questions and approvals; in a call about a coordinator it
can also read its threads and answer their questions, but sends prompts only to
the coordinator. A strip under the panel's top bar names the session, its
project and its coordinator; click the name to show the session. All sessions
on the strip (or saying "all sessions") widens the same call without hanging
up, and picking the other row of the arrow's menu switches an open call either
way; the menu ticks what the call is about now. While the call runs, that
session's sidebar row shows a small headset. Reading the session doesn't
switch your window to it; asking to see it does. If the session is closed
during the call, the strip says Closed and the call goes on. A call about one
session doesn't offer or replace the remembered last conversation. For a
session on another computer you are connected to, the call runs on that
computer with its own voice key (add one in Settings > Voice Agent on that
computer); the strip says which computer. A call stays on the computer it
started on, so picking a session of another computer while a call is open asks
whether to keep the call or hang up and call, on the computer and the phone
alike. A computer whose
Ghostex is too old for it says "Update Ghostex on <computer> to have a voice
call about one session." On the phone, "Voice Call" in a chat's ⋯ menu and when you
long-press a session starts the same call, and
the voice screen shows "Only about <title> (<project>)" with an All sessions
button.

It remembers your last conversation as a short summary, kept on your computer
until the next conversation replaces it. A new call doesn't offer it: say
"pick up where we left off" (or ask what you talked about last time) and the
agent says in a sentence where things stood and carries on from there. Once it
has, the panel shows "Remembering last conversation"; click it to read the
whole summary. Forget there, or the Forget button in Settings > Voice Agent >
Memory, deletes the summary for the desktop and the phone. A computer with an
older Ghostex still shows a "Last conversation" card with Continue and Start
fresh when a call starts. The summary is written by a small text model of the same
provider, with the same key, right after a conversation ends.

What it reads out is set in Settings > Voice Agent > Read-out. By default it
reads questions and their options whole, in plain words (code, paths, commands
and links inside them still summarized), and summarizes diffs, commands, code,
file paths and long answers instead of reading them out. Questions and options
can be set to Whole, Summarize or Omit; Diffs, Commands, Code, File paths and
Long answers to Summarize or Omit. Where two settings meet, the stricter one
wins: Omit beats Summarize, and Summarize beats Whole. With Diffs or Commands
set to Omit, Ghostex doesn't send an approval's change or command to the voice
provider: the agent says the approval's content is hidden by your setting.
Where that approval can be answered by voice, you can still approve or deny it
without hearing it; some approvals can only be answered in the terminal. Its
choices keep only what answering them does ("Allow once", "Allow and don't ask
again", "Allow for this session", "Deny"; a choice that approves every request
of the session or switches to auto mode says so); one Ghostex can't tell apart
is offered by its number. An approval whose tool doesn't say whether it runs a
command or changes files is hidden as soon as either is set to Omit. Notes
from an earlier conversation are used for Continue, for recalling it and for
the next summary only if every kind you set to Omit now was also omitted while
they were made; otherwise they are left out, and on Continue or a recall the
agent says so. For questions, code, file paths and long answers, Omit only
tells the agent not to say them: the provider still gets the text they are in.
With Questions and options set to Omit the agent says that a question waits
and you answer by the option's number or in the app. When a session's agent
writes a command or a diff into its own chat message, that text can still
reach the provider: when you have that message read to you, and in a call
about that session, which starts with its latest messages. Whole exists only
for questions and options. Long questions and options can be shortened. What
a session waits on, as the agent lists it, can carry a question's words in
full.

It needs an API key: pick xAI Grok Voice (the default) or OpenAI GPT Realtime
in Settings > Voice Agent, pick a voice, and paste the provider's key there
(xAI keys come from console.x.ai, OpenAI keys from platform.openai.com). The
key is checked with the provider before it is saved, kept encrypted on this
computer and never shown again. If a saved key can't be read anymore,
Settings > Voice Agent says so on its row: paste it again. For OpenAI, when
Codex is signed in with ChatGPT on this computer, Use my ChatGPT sign-in
(beside Save) uses that sign-in instead of a key: Ghostex reads it from Codex
each time and never refreshes it, so when it has expired, run Codex once and
call again. Voice calls work on it; the memory summary and OpenAI Dictation use
your OpenAI API credits. The provider bills your account while a
conversation is open. When the provider refuses a conversation (for example
xAI answering "payment required" because an X subscription's included usage
is used up for the moment), the panel shows the provider's own reason.

Settings > Dictation > Past recordings lists every recording you made with
Dictate, on the computer or the phone, newest first and grouped by day, with
its text, "This transcription was dismissed" with Recover for one you
cancelled, or why it failed with Try again. Hover a row to Play it, Download
the audio, Copy its text, Transcribe it (the text is copied to your clipboard
too) or Delete it; the search field finds dictations by their words.
Recordings stay on this computer for 60 days, or until you delete them, about 0.3 MB for each
minute of speech.

Ghostex cancels the agent's own voice from the speakers, so it works without
headphones, on a Mac, Windows and Linux alike. It uses the computer's default
microphone and speakers; when you plug in a headset or pick another default
device in the sound settings, it switches to it. If Ghostex can't use the
microphone, allow it: on a Mac under Microphone in System Settings > Privacy &
Security, on Windows with Microphone access and Let desktop apps access your
microphone in Windows Settings > Privacy & security > Microphone.

On the phone (Android or iPhone), the Voice button in the bar at the bottom of the session
list (and the headset at the top of a session) starts the same conversation with the voice agent on the
computer you are looking at. The key stays on that computer; the phone never
stores one. When the agent shows a session, the voice screen offers an
"Open <session>" button that opens its chat while the conversation keeps
going, and the computer's window switches to it too unless someone is typing
there. The conversation keeps going while you move around the app, switch
apps or lock the phone, with a "Voice mode on" notification that has Mute and
Hang up (in a push-to-talk call, Talk instead of Mute: tap it to start talking
and tap it again, now Send, to send), and it reconnects by itself after a
short network drop. On an iPhone the conversation is a call instead of a
notification: the lock screen, the Dynamic Island and the green call pill
show it with Mute and End, and it stays out of the Phone app's Recents. In a
push-to-talk call a Live Activity on the lock screen and in the Dynamic Island
shows the call's state with Talk (Send while you talk), so you can talk with
the phone locked; allow Live Activities for Ghostex when the iPhone asks. It talks
through the phone's speaker, or a Bluetooth headset or car hands-free link
(CarPlay on an iPhone) when one is connected, and pauses while a call or a
navigation prompt plays; on an iPhone a phone call coming in offers to hold
the conversation (it goes on when the call ends) or end it.
In a call about all sessions, an updated phone app shows a line above the captions: "All sessions"
with how many of the listed sessions wait on you and work, and its Sessions button lists the
call's sessions (up to 40, waiting ones first, a coordinator with its number
of threads): each row has its status dot, its title, and its project and
state. When the list is cut at 40, or a connected computer can't be reached,
the line says so ("40 of 41 listed", "1 computer unreachable") and the list
names that computer. Tap one of the computer's sessions and the call is about that session
from then on, as if you had started it there (the line becomes "Only about
<title>" with All sessions to go back); the list closes and can't be opened
while the call moves. Sessions of another connected computer
are listed dimmed and can't be tapped, because a call about one session runs
on that session's computer. A computer with an older Ghostex sends no list, so
the line and the button don't show.
The phone's voice screen has the same voice picker (tap the voice name under
the computer's name) and a small speed button beside it that opens the list of
speeds, the same gear for the call mode, and the same talk button between
Mute and Hang up: press and hold it to talk and let go to send, or slide your
finger off it ("Release to cancel") and let go to send nothing; slide back on
to keep talking. Stop talking is a pill above the buttons while the agent
speaks. The call mode is also in the phone's Settings > Voice. With an updated phone app and a
computer that reports the language settings, the page also has a Language row, in every call
mode, for the language the voice agent speaks in calls from the phone. While Regular is picked,
an Answer when I say … switch under the call mode names that language's turn words, and while
the switch is on, the turn words to edit follow it. An older phone app, or a computer without
the language settings, shows the earlier Answer when I say "reply" switch while Regular is
picked, and no Language row or turn words; a computer too old for the switch shows none of
them. On an updated computer, the older phone app's switch still names "reply", "over" and
"go ahead", although the words in effect can differ (in a
Regular call with the switch on, the call's spoken introduction names them); the updated phone
app shows that earlier switch only for a computer without the language settings, which still
ends a turn on those three words only in a Regular call with that switch on.
They save the computer's settings, so the desktop and the phone talk
with the same voice at the same speed and in the same mode. Once a call
recalled the last conversation, it shows "Remembering last conversation" with
Forget (a computer with an older Ghostex still offers the "Last conversation"
card with Continue, Start fresh and Forget).
With a phone app version that has waiting music (it comes with a new app version, not with an
update of Ghostex on the computer or an over-the-air update of the app), a live voice call from
the phone plays quiet waiting music while the agent works: once the agent has first spoken in the
call, it starts when the agent has been thinking or running a tool for 1.5 s without a break,
fades out as soon as the agent speaks or you talk, and stops when the call ends. It plays in the
call's own audio and never plays in recorded-turn calls, Dictate or Read aloud. Its settings
are in the phone's Settings > Voice under Calls on this phone and are kept on that phone, not on
the computer: a Waiting music switch (off until you turn it on), its own volume from 0 to 100 %
(30 % by default), and a choice of pieces, each with a short preview that also works while the
switch is off. Calls from the desktop have no waiting music.

The voice agent is a built-in extension, on by default; its settings are
Settings > Voice Agent, under Input in the Settings sidebar right below Dictation.
Turn it off with its switch on Settings > Extensions (the Voice
agent card) and the headset and its arrow leave the top
of the window, the voice agent hotkeys stop working and leave Settings >
Hotkeys, a call that is running ends, and the phone app hides its headset,
its sessions' Voice Call rows and Voice Call for that computer, and Settings >
Voice Agent leaves the sidebar. Dictate keeps working: Settings > Dictation
still shows the key its engine needs and Past recordings. Turn it back on and everything returns, with your voice
settings as you left them.

Settings: `voiceAgentHidden` (off by default, which keeps the voice agent on), `voiceAgentProvider`, `voiceAgentXaiVoice`, `voiceAgentOpenaiVoice`, `voiceAgentSpeed`, `voiceAgentCallMode`, `voiceAgentWaitForReply`, `voiceAgentLanguage`, `voiceAgentTurnWords`, `voiceAgentReadQuestions` (whole by default), `voiceAgentReadDiffs`, `voiceAgentReadCommands`, `voiceAgentReadCode`, `voiceAgentReadPaths` and `voiceAgentReadLongAnswers` (summarize by default; these six are changed in Settings > Voice Agent or in the phone's Settings > Voice, which also works for a computer that runs only gxserver, and not with `ghostex settings set`); the Memory row (`voiceAgentMemory`) forgets the remembered conversation. Hotkeys: Toggle Voice Agent, Session: Voice Call, Hold to Talk (`holdToTalk`).

## Freefall (Mac, Linux and Windows, off by default)

Say or type what you want done on your computer and Freefall does it: it looks
at your screen, clicks and types for you, and tells you what it did. Freefall is
an open-source project by Walid Boulanouar and contributors (MIT license) that
Ghostex installs and runs for you. Turn it on with its switch on Settings >
Extensions (the Freefall card); a parachute button then shows in the rail.
Click it to turn Freefall on and click it again to turn it off. The first time,
the panel that opens at the top right asks before it installs Freefall (it
downloads a checked version from GitHub; it needs Python 3.11 or uv and takes a
few minutes). On a Mac it also builds a small helper (it needs Apple's Command
Line Tools), and macOS then asks Ghostex for Screen Recording, Accessibility and
Microphone. On Linux it runs on Hyprland and sway (Omarchy uses Hyprland),
through Ghostex's own fork of Freefall, and needs PipeWire for the microphone.
On Windows it runs through the same fork and needs git; it works whether
Ghostex's server runs on Windows or in WSL. Windows draws a yellow border
around the screen while Freefall sees it.

Freefall starts in Live: it listens the whole time, and Mute stops it hearing
you. The panel's Live button opens a small menu to switch to Ask (hold the talk
button or type a request) and back at any time, and to pick how it acts: Dry
run (it says what it would do), Background (it acts without taking your mouse
and keyboard; on a Mac, and on Windows inside the one app set in Keep to one
app; not on Linux) or Drive (it moves your mouse and types, only
when Allow Drive is on in Settings > Extensions > Freefall). Before it sends, deletes or buys
something it asks first (on Linux and Windows the question shows in the panel
with Allow and Don't allow). On Windows it types one character at a time and
pauses if you use the keyboard or mouse or another window comes to the front. Stop ends what it is doing; the X turns it off.

Settings > Extensions > Freefall picks how it starts (Live or Ask), the live voice model, the
model that works out the steps (or your own with Custom), the quick checks
model, how it acts, Allow Drive, and an app to keep it to (not on Linux yet). Its API keys are
saved there too: they stay on your computer (or are read from 1Password with an
op:// reference) and are never shown again. The OpenAI key is the same one the
Voice agent uses.

You can also use Freefall from your phone, in an open Remote screen, while
Ghostex is open on the computer. Type or dictate what you want, watch what it
does, switch between Live and Ask, choose how it acts, stop it, and answer the
questions it asks before it sends, deletes or buys something. It needs Allow
remote screen on (Settings > Devices > Remote screen) and a phone that computer
has allowed; any other paired phone can only see what Freefall does, stop it and
turn it off. Turning the Freefall extension on, saving keys, choosing models and
Allow Drive are done on the computer.

Settings: `freefallEnabled` (off by default), `freefallStartIn`, `freefallLiveModel`, `freefallModel`, `freefallCustomModel`, `freefallDecider`, `freefallInputMode`, `freefallAllowDrive`, `freefallTargetApp`.

## Remote machines, web, and mobile

Ghostex is a client/server system: gxserver runs on each computer and owns its
sessions, so any client can control agents on any machine.

### Several computers as one workspace

Answer "can my computers share projects, move a conversation to another
computer, or let agents talk to each other?" from here. The short answer is
yes to all three: a coordinator's threads can run on another computer and
report back, any agent can message sessions on another computer, a
chat can move to another computer, and every computer's
projects share one sidebar. Add each computer in Settings > Devices on the
computer whose sidebar should show it (From another computer below); for
agents, a connection from either side is enough.

- **Threads on another computer (yes)**: a coordinator can run its threads
  on any connected computer, and they report back to it like threads on this
  computer. Ask it in plain words ("run this in a thread on my Windows PC"),
  or `ghostex coordinator start-thread --computer <name>`.
- **Which computers are free**: Ghostex knows whether you are using each
  computer and how much room it has, so agents can run work where it won't get
  in your way. Click a computer's status line in Settings > Devices to see its
  processor, memory, storage, graphics card, power and running sessions; the
  phone's Devices list shows the same line ("Free, away since 14:46", "In use
  since 14:05"). `ghostex computers` prints the table, `--json` the same for
  scripts. Set the rule for each computer in Settings > Coordinators > Where
  threads run: **Always**, **Only when I'm away** (you are away after 15
  minutes without input unless you change **I'm away after**, and at once when
  the screen is locked or asleep) or **Never**. Until you choose, the computer
  you work on is Always and every other one is Only when I'm away. The rules
  cover coordinators' threads and agents started from another computer; what
  you start yourself always starts. While you use a computer set to Only when
  I'm away, agents may start only light work there (reading and writing, no
  builds or tests; the agent judges what is light), and work already running
  there keeps going at low priority, so your apps get the processor first.
  Clicks and typing by agents don't count as you. New work also waits when a
  computer has less room than **Keep memory free** and **Keep storage free**.
  A computer that can't tell whether you are there says "can't tell", and
  agents treat it as in use. Only whether it is in use, since when and these
  numbers leave a computer, never what you do on it, and only to your
  computers with Agent access on. Agents can't change the rules. A computer
  with an older Ghostex says "update to see this" and starts work only when
  you name it.
- **Agents message each other across computers (yes)**: any agent can
  message, start and read sessions on a connected computer, and that
  computer's agents can do the same here, while the computers are connected.

  ```bash
  ghostex computers                                   # connected computers, and which are free
  ghostex sessions --computer <name>                  # its projects and sessions, with ids
  ghostex agents create <agent> --computer <name> --project-id <id> --task "..."
  ghostex agents send <session-ref> "..."             # a ref from that computer goes there
  ghostex agents send --main-coordinator --path <folder> --computer <name> "..."
  ghostex read-session-chat <session-ref> --last 2 --format text
  ghostex coordinator start-thread --computer <name> --title "..." --task "..."
  ghostex coordinator start-thread --computer auto --title "..." --task "..."  # a free one
  ```

  It needs Ghostex 10.44 or later on both computers and **Agent access** on
  (Settings > Devices, the machine's Edit dialog, Advanced; on by default).
  Agents there can start, message, read, sleep, wake and close sessions,
  nothing else.
- **Move a chat to another computer (yes)**: click the pill above the chat box
  that names the project and branch, then the computer at the top of its card, and
  pick the other one. The same chat goes on there, with its history, title, unsent
  text, pictures and files. The code changes don't travel, so commit and push them
  (or pull them on the other computer) first. It works from this computer to a
  remote one, back, and between two remote ones, when both run this version of
  Ghostex and the other one has the project. Ghostex doesn't move a session by itself when a
  computer runs low on memory or disk; the Memory guard only acts on that
  computer's own sessions. Low memory and disk warnings are off by default:
  turn them on per computer under Settings > Extensions > Staff picks (or Beta) > Low
  memory and disk warnings (`computerLoadWarningsEnabled`); the Resources
  popup works either way. With them on, when a computer is low on memory
  (sustained for 60 seconds so short compile spikes are ignored) or has under
  20 GB of disk free, a notice at the bottom of the sidebar says so and names
  that computer ("Disk almost full on M7-Desktop", "Memory low on …"), one per
  computer; it goes by itself once there is room again. Disk notices send a
  bell row and phone push right away; memory notices stay a quiet sidebar row
  at Warning and ring the bell and paired phones only at Critical or after 5
  minutes of sustained tightness. Clicking **Memory low** opens the Resources
  panel for that computer (on desktop and phone) so you can see what is using
  RAM and stop a build, sleep idle agents, clean safe `/tmp` files, snooze
  alerts for 2 hours, or choose Ask an agent… from its ⋯ menu. Clicking **Disk
  almost full** starts a new No project session on that computer with a
  message typed but not sent, asking the agent to free up space: it does the
  clearly safe cleanups itself (caches and build outputs that come back on
  their own, the trash) and puts everything it is not sure about on a Live
  page, with sizes and how to remove each, for you to choose. Read it, change
  it if you like, and press Enter. Clicking again opens that same session
  instead of starting another. To hide the notice, click its ×, or mark its
  bell row read or dismiss it: it stays hidden on every device until that
  computer has room again (30 minutes of calm for memory), and comes back only
  if it runs low again later. Turning off "Warn when a computer is low on
  space" (Settings > Extensions > Storage, `storageLowSpaceWarning`) stops the
  disk notification; the sidebar notice still shows.
- **One sidebar, shared projects (yes, the default)**: with Computers set to
  One list (Settings > Sidebar, `sidebarSeparateByMachine`, the default) every connected computer's projects and sessions are in one
  Project sidebar, with no tab per computer. A project on several computers
  (the same git remote, else the same folder name) is one entry with the
  sessions of every copy; each session shows its computer's name, and the
  project header shows the computers' icons (click one to hide that
  computer's sessions in that project). Spaces and project groups are shared
  by all of them. The Unified sidebar (`sidebarView` `unified`) is one list of
  every computer's sessions too. If you see a tab per computer, Computers is
  set to A tab each: choose One list. To put a project on a computer that
  doesn't have it yet, right-click the project > More > Clone on… and pick the
  computer.
  Computers that aren't connected stay in the list, faded, unless Hide
  sessions and projects from computers that aren't connected is on
  (`sidebarHideDisconnectedMachines`). Details: One list for every computer,
  in the Sidebar section. A session runs on one computer: each computer runs
  its own sessions with its own CPU, memory and files.
- **Machines on demand**: Ghostex doesn't make new computers for you. Add
  each computer you own in Settings > Devices. For a machine per task in the
  cloud, use a Cloud Box (see Cloud Boxes below): its sessions sit in their
  project in the same sidebar.

### Connecting a phone, another computer, the web app

- **From a phone**: the sidebar menu (☰) > Connect a Phone, or the Connect a
  Phone line at the bottom of the sidebar, shown while no phone is paired (its
  × hides it; the menu row stays). If an agent waited for you while you were
  in another app and no phone is paired, a "Follow this on your phone" card
  offers the same window (twice at most). When a connected phone runs a
  Ghostex app too old to get updates (before 12.5.0), an "Update Ghostex on
  your phone" card there opens the App Store or the Android download. One window,
  Connect a device, opens with three ways listed at its left (Phone, Computer,
  Tailscale) and turns Easy Connect on by itself (if SSH access is off, it asks
  for an admin password once), then shows the code under Phone. The code there
  is small: click it to show it large enough to scan, and click it again or
  press Escape to go back. Easy Connect needs its helper
  (Tailcat), which the Ghostex app doesn't carry: on a computer that doesn't
  have it yet, the window says "The Easy Connect helper isn't installed yet"
  with Install the helper. Ghostex then downloads its build tools (about
  65 MB) and builds the helper on this computer once, which takes a few
  minutes; the window shows each step (downloading with a percentage,
  unpacking, building, finishing) and the code appears in the same window when
  it is done. On Linux, Ghostex downloads its own checked copy of the helper
  instead of building one, and runs Easy Connect only with that copy, never
  another `tailcat` on the computer. If that gives a computer that already
  used Easy Connect a new address, Ghostex shows "Easy Connect is more secure"
  once, listing the phones and computers that need to pair again, each with
  Reconnect (it opens Connect a device with a new code); a row reads
  Reconnected once that device has paired again. The install keeps going if you close the window. A failed
  install says why in plain words (for example that the computer seems
  offline) with Try again; meanwhile, phones on Tailscale or on your own
  network can still connect. Turning Easy Connect on any other way (its
  switch, `ghostex tailcat enable`) also starts the helper's install when it
  is missing, and Easy Connect starts on it once it is in. On the phone, the first screen lists the steps (get Ghostex
  on the computer, open Connect a Phone there (older phone apps say Connect a
  Device), scan its code here) and Scan
  the code opens the scanner: two steps, with the camera in the second (on an
  iPhone, Open the scanner there opens Apple's scanner; on Android the camera
  is right in the step, with a light button). It won't scan gives tips. If the
  phone can't scan it, click Copy the code under the code and tap Paste a code
  instead on the phone (also under Other ways to connect on the first screen,
  beside Use Tailscale). The code works once, for three minutes. To add a
  computer with no code at all, tap Use SSH details (a small link on the
  first screen and on Add a computer) and type its name, SSH host (an IP or
  host name the phone can reach, such as its Tailscale IP or its address on
  your own network), SSH username and password, or generate a key under
  Advanced; the computer needs SSH access on. "Need the
  app?" at the bottom of the window links to the Android app and to the App
  Store for iPhone. Computer in the window's list shows another computer's two
  steps and the code to copy. Tailscale in the list says what it is for and
  shows its checklist as it stands (Tailscale running on this computer, SSH
  access, Tailscale on the phone, the code), with a button to Settings >
  Devices > Tailscale, where its code and its switch are; while Tailscale is
  off it says so, and the button leads to where it is turned on.
  Settings > Devices holds everything about your computers and phones. Pairing & access
  shows phones and computers that can reach this machine (Easy Connect's switch, Connect a Phone, Connect a Computer and
  every paired or waiting device, whether Easy Connect is on or off; while SSH
  access is off it says so with Turn on, and while the Easy Connect helper
  isn't installed it says so with Install, the install's step while it runs,
  and Try again when it failed). Saved computers shows this machine's
  outgoing connections and Add a computer. The desktop sidebar and New
  Session also show computers reachable over an existing computer link.
  With Agent access on, you can pick a project, start a chat and stop it.
  For terminal, files and remote screen, add the computer under
  Settings > Devices > Saved computers. Devices also includes
  This computer (its name, set by the system, its icon and SSH access,
  with the macOS, Windows or Linux steps to turn SSH on by hand), Tailscale
  (another way in for tailnets; its code sits behind a click-to-show QR with
  Copy as text), Remote screen and Advanced (Relay, ports, allowed keys, the pairing address,
  raw status; listed on Experience > Advanced, or while the relay is not
  Ghostex's own).
  The phone's own camera can scan the code too: the QR is a ghostex.dev link,
  so with an up-to-date Ghostex app installed the camera opens the app straight
  into pairing, on Android and iPhone.
  Scanning doesn't pair the phone by itself. The phone shows Check your
  computer with a 4-character PIN such as K7M4 (three words when the phone app
  or the computer's Ghostex is older) and how long it still waits (The
  computer shows nothing says where to look), and the Connect a device window
  turns into "Is this your phone?" with the phone's name and the same PIN or
  words. Approve only if they are the same; Not my phone says no. After Approve the window
  says "<phone> is connected"; click Done, or Connect another phone. If the
  window is closed, the same question shows as a notice, and in Settings >
  Devices at the top of the device list; phones already paired can approve too.
  After three tries in 15 minutes, or three refusals, the computer takes no new
  ones for 15 minutes ("Too many pairing attempts"): wait, then try again.
  Approve is one click unless Settings > Permissions' Approve with is set to
  Touch ID or password. When it works, the phone opens your sessions
  with "Connected to" the computer on top. When it doesn't, the phone stays on
  a screen that says why (nobody approved in time, the code was used up, the
  computer said no, the words did not match, the computer can't be reached)
  with Scan again and Paste a code instead. A code lasts three minutes, works
  once, and only the Connect a device window makes one; no agent or command can
  get it. The phone's sign-in key lets it
  open terminals and run Ghostex there, but not forward your SSH agent or
  windows.
  Without the app, the link opens a ghostex.dev page that says how to install
  it. An older phone app can't read the new code with its own scanner: update
  the app first.
  The Android app is the `ghostex-android.apk` on the GitHub release, built
  for 64-bit (arm64) phones. If Android says "App not installed as package
  appears to be invalid", uninstall any other Ghostex build first (one you
  built yourself is signed differently) and install the latest release's APK;
  if it still fails, `adb install ghostex-android.apk` from a computer shows
  the real reason.
  To look around with no computer and no account, open the phone app and tap
  **Try demo experience**, the small link under Scan the code on its first
  screen (with a computer already added: Devices > Open demo). The Sessions
  list opens for **Demo experience**, with sample projects (Atlas API, Side project, Wander). A chat
  answers with a reply saved in the app, the terminal is a script (`ls`,
  `pwd`, `git status`, `help`), and Web Preview shows a page saved in the app.
  Nothing is sent over the network, and voice is off. Remove it in Settings >
  Demo experience > Remove demo experience. Pairing a real computer is separate.
  The phone app keeps itself up to date: most releases download in the
  background and apply the next time the app starts. When an update is ready,
  or a release needs a new app, an Update button shows at the top of the
  Sessions screen: it restarts into the update, or gets the new app (the
  GitHub APK downloads it and opens Android's installer; Google Play,
  TestFlight and the App Store open their page). The phone's Settings >
  Updates starts with the Ghostex version the phone really runs (an update
  can bring a newer Ghostex than the app's own version: a 12.5.0 app can run
  12.9.0, and then needs no new app) and Check for updates, which checks for
  a new update and a new app at once; while one waits, that card shows
  Restart to update or the new app's download instead. Release notes on
  GitHub, under it, opens https://github.com/maddada/Ghostex/releases.
  Details lists the app's own version and where it came from, and the update
  it runs (its date, id, commits and what's new).
  With Auto-reconnect on disconnect enabled in the phone's Settings > Connection, the phone
  checks the connection when you return to the app or its network changes and
  reconnects interrupted agent terminals. Choose Reconnect from the computer's
  menu to start a fresh connection. Easy Connect does not
  require the separate Tailscale app; the Tailscale connection option does.
  While everything works, the Sessions screen says nothing about connections:
  no "Connected to" line and no "Refreshing" line. Each computer's own icon
  shows its link instead: green is connected, yellow is slow, red can't
  connect. With Computers set to One list the icons sit in a row at the right;
  on A tab each, each computer's tab carries its own icon. Tap an icon (or the
  failure line) to open the Connections sheet: every computer, the ones with
  problems first, with the way the phone reaches it and how long a round trip
  takes. The way is Tailscale with its address, or, for Easy Connect, Private
  Relay (Ghostex's own relay, or a relay you run), Global Relay (Tailscale's
  public relays), Direct (phone and computer talking straight to each other) or
  Same network (both on the same local network). For a computer
  that can't connect, the sheet says why in plain words and what to do (for
  example "Tailscale is off on this phone" with Open Tailscale, or the
  failure's reason with Remote Settings), with Retry. Logs and Connection
  settings are at the foot of the sheet. If the connection fails while saved
  sessions are still visible, the failure line says so for every computer ("2
  computers aren't connected"); it says "Connecting to" a computer only after
  five seconds. The old amber "Tailscale isn't connected" card and its reminder
  toggle are gone.
  Slow-connection check: while you use the phone, it times each connected
  computer's round trip every 15 seconds. A computer counts as slow when its
  round trip stays over 400 ms for 30 seconds, or when its link drops twice in
  five minutes, and as fine again after a minute under the limit. A slow
  computer's row in the Connections sheet offers Send logs.
  Settings > Connection starts with a map of your computers (tap one for Open
  screen, Manage and Remove computer), then lists every computer with its
  status and its live way of connecting (each opens that computer's page),
  then Auto-reconnect on disconnect and Troubleshooting > Logs. Logs is also in the menu at the top of the Sessions
  screen (☰), and Settings search finds Computers and Logs. Logs shows the
  phone's connection and status events, kept across restarts (the newest 2,000);
  Copy copies them, and Export saves them as a text file through the share
  sheet (AirDrop, Files, Mail) with the same personal details replaced as Send
  to developer. When a computer is busy (it refused the phone another channel)
  its line says "Ghostex is busy on <computer>" and Ghostex tries again by
  itself; its Reset connection button starts the connection over, which ends
  programs running in open terminals that aren't agents (open those again).
  Send to developer,
  beside Copy, first opens a review step that says what the report holds (the
  phone's connection and status events, the app version and phone system,
  routes and timings), what is replaced (IP addresses, user names, computer and
  host names, keys) and what is never sent (sessions, chats, prompts, terminal
  text). It says plainly that sending files a public issue in the Ghostex
  repository on GitHub, through feedback.ghostex.dev. You can add a note and
  your GitHub username (the one Send Bug / Feedback remembers), and show the
  exact text. Nothing is sent until you press Send. In the demo computer the
  route line reads "Sample, on this phone".
  To find a session on the phone, tap Search in the bar at the bottom of the
  Sessions list (beside Voice, Web and Devices) and type part of its name or tag, or words
  said in the chat; it searches the open and closed sessions of every connected computer
  like the desktop's Sessions search: newest first, and with words typed one list, best
  match first, with the matched chat words under each chat after "You:" or the agent's
  name (words said in chats are matched once that computer runs this release or later).
  Tapping an open session opens it; tapping a closed one (shown
  with a hollow dot) brings it back on its computer and opens it. Closed
  sessions appear once that computer runs an up-to-date Ghostex.
  A phone that signs in over Tailscale, the local network or SSH (not Easy
  Connect) needs no pairing: its SSH login is enough, so it reads, replies,
  stops, types and approves from its first sign-in (with the phone app from
  this release; an older phone app still asks once, and Ghostex on the computer
  shows "Is this your phone?" with three words to compare). Computers you reach
  over SSH don't pair either, and a computer you add under Settings > Devices
  lets the agents on both computers reach each other at once. With the
  computer's Agent access off they don't. Such a phone never gets Easy Connect
  by itself: the first time it connects to a computer whose Easy Connect is
  on, the phone app asks "Fall back to Easy Connect?" (Fall back or Don't fall
  back, neither picked for you), and only a Fall back asks the computer to add
  it (your own Tailscale phone is added at once; another one waits for Approve
  on the computer). The answer can be changed later with Fall back to Easy
  Connect on the computer's page in the phone app (Devices > the computer)
  or on its card in the Connections sheet; while it is off, the phone never
  uses Easy Connect for that computer. While Easy Connect is off, no phone or
  computer can be added to it in any way, and the phone connects to that
  computer only the way you set it up (SSH over Tailscale, say).
  Paired devices are listed and can be removed with one tap, on the computer or
  on any paired phone (on the phone, Devices > the computer lists them under
  Devices that can reach <computer>).
  Each phone pairs with its own device key, kept in its Secure Enclave or
  Android Keystore, and gets an access token tied to that key, so removing it
  revokes its sign-in key, access token and right to approve. Its open Ghostex
  chat, terminal, and browser connections close at once, including over
  Tailscale or your local network. Pairing a phone again replaces only that same phone's
  earlier pairing (proven by its device key), and an Easy Connect key belongs to
  one device: a pairing that names a key another paired device holds is refused,
  and the message names that device and the day it paired, so you remove the
  right one. Phones paired before Ghostex 11.1.0 no longer connect
  and are listed as "pair it again": scan a new code from the phone, or remove
  them. Only paired devices can connect, always: a removed phone can't even
  reach the computer through Easy Connect, and a new phone gets in only while
  the Connect a device window is open or it waits for approval (paired phones
  reconnect once when the window opens and about a minute after it closes).
  Another computer connects with one window on both: open Connect a Computer
  (the sidebar menu, Settings > Devices > Pairing & access, or Computer in the
  Connect a device window's list) on both computers. Each shows its own code
  with Copy, and a box for the other computer's code: copy the code on one
  computer, paste it on the other and click Connect both ways (either way
  round works). Both computers then show the same 4-character PIN, such as
  K7M4 (three words when one of them runs an older Ghostex); click Approve on
  the computer whose code it was only if they match. The computer that pasted shows each step in one list (Approved,
  signing in) until "<computer> is connected". It signs in with its own key,
  sent when it paired, so no password is asked; only when the other computer
  runs a Ghostex from before this release, which doesn't keep that key, does
  the window ask once for that computer's username and password, and a key
  that stops working falls back to that saved password.
  Connect both ways starts on for new code pairings. Expand Advanced to see
  the switch. Hover over or press its info icon for details. Turn it off before you
  connect to keep only this direction. When the first login succeeds, the
  return request uses this computer’s signed code. Each computer still enforces
  its approvals. If this computer needs SSH, a code or owner approval first,
  finish that step and choose Connect both ways. A return failure leaves the
  first direction available. Update an older computer before trying again.
  To add the return later, open Settings > Devices, select the saved computer
  and choose Connect both ways. Confirm on the connection screen. Reconnect
  an offline computer first. A computer this one is already connected to, with
  a code or over SSH, needs no extra approval for this. Only an older Ghostex,
  or Windows reached over SSH, asks once: approve "Let <this computer> manage
  <that computer>?" in Ghostex there or on a phone paired with it.
  On a phone paired to both, use the first computer’s Connect to another
  computer page. Choose one or both directions, or add just the return.
  Existing Agent access switches stay as set. A failure says what happened in
  a line or two with one button that fixes it (Try another code, Reconnect,
  Try again). The window has three tabs: Code (the flow above, the one it opens
  on), Headless server and SSH details. Headless server is for a computer with
  no screen that you use through a terminal (a VPS, a Raspberry Pi): gxserver
  must be running there, run `ghostex computer-code` in its terminal (the tab
  has a Copy button for the command; add `--copy` to put the code on that
  terminal's clipboard too), paste the code it prints into the same box, click
  Connect both ways, compare the 4-character PIN on both screens, then approve
  there (type y in its terminal, or approve on a phone paired with it). SSH details holds the
  Add a computer form itself (the same one Settings > Devices's Add a computer
  dialog shows): name, SSH host, SSH username and SSH password, and under
  Advanced the agent access switch, SSH port, identity file, Windows WSL
  distribution and reuse of an existing SSH connection. Add computer saves it
  and closes the window; Ghostex then connects it and asks before it installs
  gxserver on a computer that has none. To re-pair a computer paired before 11.1.0,
  open it in Settings > Devices there and paste a new code.
  A computer's code is the text Connect a Computer shows under "<its name>'s
  code": it names that computer and carries a one-time secret. It works once
  and lapses after three minutes, and a new one appears when it does. In the
  app it is in the Connect a Computer window (the sidebar menu, or Settings >
  Devices, where Add computer opens the same window); Connect a Phone is for
  phones. A server with no Ghostex app (a Linux
  box in the cloud, a headless machine over SSH) has no window to show it in:
  run `ghostex computer-code` there (`gxserver computer-code` does the same) in
  your own terminal, not in a Ghostex session. gxserver must be running on it
  with Easy Connect on (`ghostex tailcat enable`). To connect your computer A
  (the server) to your computer B (which has the app): run `ghostex
  computer-code` on A and leave it running; on B open Connect a Computer, paste
  A's code into "The other computer's code" and click Connect both ways; B
  shows "Check the PIN" with a 4-character PIN; A's terminal then prints "<B>
  wants to connect. PIN: K7M4" (three words when B runs an older Ghostex).
  While A has neither the Ghostex app nor a paired phone, it asks "Does this
  PIN match the other computer? Approve it? [y/N]"; if it is the same on both,
  type y (n turns it down); with Settings > Permissions >
  Approve with set to Touch ID or password, y first asks Touch ID,
  Windows Hello or the system password on A (on a Linux server with no screen
  or polkit agent it can't, says so, and leaves the request waiting). Once A has an owner (the
  Ghostex app on another of your computers, or a paired phone), the code prints
  at once, and B waits to be approved there: the card asks "Let B connect to
  A?" with the same PIN, and A's terminal names where to approve (A's
  own screen is never needed; the terminal can't approve it). When A's only
  owner is A's own Ghostex app (one you never look at), a computer that joins
  can be let in from A's terminal with y. It gets the connection only, not a
  key of its own, so B then asks once for your login on A (your username and
  password there, or the SSH key you already use). Once signed in, B manages A
  by itself: it approves A's new phones and computers, and A's terminal
  approves nothing more. When B runs an older Ghostex, or A is a Windows
  computer, B asks first: approve it with y in the same terminal after
  matching its PIN or words. The command stops after the first computer you
  approve (run it again to connect another), after 10 minutes with nobody
  waiting, or when you press Ctrl+C, and B then finishes signing in as usual.
  `--copy` also puts each code on the clipboard (on a server reached over SSH,
  your terminal's clipboard, when your terminal allows that), so the long text
  needn't be selected by hand. On B, the PIN screen tells you to approve
  "Let B connect to A?" in Ghostex on a computer or phone that owns A (A's
  terminal names them), or to type y in A's terminal while A has no owner yet.
  `--once` or `--json` only print the code and exit, so approve the new computer
  in the Ghostex app (or on a paired phone) within a minute instead. In a
  terminal that can't answer (no keyboard input), it says to approve in the app
  or on a phone.
  Devices brings connection checks and controls together. Overview shows the
  graph, and the tabs beside it (Pairing & access, Saved computers, This
  computer, Tailscale, Remote screen, Advanced) hold the settings. Your
  computers under the graph lists each computer with its status and its ⋯
  menu. Add computer and a ⋯ menu are at the top. Devices checks your
  computers quietly each time it opens and shows Check now at the top only
  while a connection fails (otherwise it is in the ⋯ menu). Choose a computer
  on the graph to open its screen, edit it or remove it. Remove asks first.
  It forgets the outgoing connection here, even if the computer is offline.
  It leaves the other direction, files and sessions alone. To revoke incoming
  access separately, use Pairing & access on the receiving computer.
  Browser removal opens the desktop for owner confirmation. On a phone,
  removal also clears local saved keys and cached lists.
  Settings search and existing links lead to the same controls.
  Open Settings > Devices, or Manage Devices on a computer tile's right-click
  menu. Devices is also in the left rail's ⋯ menu, where you can pin it to the
  rail; it opens the same Settings page. On a phone, choose Settings >
  Connection.
  The check asks directly connected computers for reports. Select an arrow
  for its direction or drag between computers to review a pair.
  One-way means only the named source has a confirmed saved connection.
  To add the reverse, choose One-way, then Connect both ways on the
  source computer, any computer connected to both, or a phone paired to both.
  Review the named return direction and approve when asked. The existing
  direction stays in place.
  Both ways describes saved connections. Check each arrow for reachability.
  Recheck after pairing. An old or missing report cannot prove a missing
  direction. Reconnect or update Ghostex there and retry. A browser can
  show fewer reports than the desktop. Use the desktop or a paired phone.
  To link two computers, drag one onto the other on the map, or choose Connect
  two computers… in the ⋯ menu at the top and pick both. Click a computer on
  the map, or choose Connections… in its ⋯ menu, for its connections under the
  list; a switch there pauses a connection without removing it.
  Remote screen and Agent access have separate permissions. What the arrows
  mean and, while a connection is failing, Connection details are in the ⋯ menu
  at the top; Show the 4 checks lists what passed and what didn't. Copy check results leaves out names, addresses and keys.
  Each computer checks its own services and eligible saved tunnels. A port
  listening locally does not prove a login. An approved backup tunnel can
  answer a Ghostex health request without verifying identity or agent access.
  Disabled or unapproved paths are skipped. No fresh SSH login is made.
  Connected (Channel live in `ghostex computers check`) verifies session-list
  access and a temporary diagnostic
  message and readback. The check never starts a model or sends chat messages.
  For a separate real test on a directly connected computer, choose Test
  Codex… under Connection details (in the ⋯ menu while a connection fails) and confirm
  Run once. This requests a fixed reply in a temporary
  read-only Codex session there. It may use account quota and leave logs.
  Older computers may need updating. While nothing fails, Devices checks
  again by itself every five minutes.
  From one computer use `ghostex computers check [--json]` for the checks
  without a model. A phone's last contact is historical evidence only.
  **Your mesh** (Your computers in Settings > Devices) lets you add a computer
  once so its agents and those on every other computer in it can work with each
  other, with no approval for each pair. Click Add to mesh beside a computer there, or
  leave Add it to your mesh on while you connect a new one. You approve it once, on the computer you add it from; one that is
  off joins when it next connects. Every computer needs Tailscale and a
  Ghostex with this feature. They connect directly when they can; when two
  can't, the mesh hub passes their encrypted traffic on and can't read it.
  Pick a computer that is usually on. When the hub is off, computers that
  connect directly carry on, and Ghostex offers Use this one. Use as hub in a
  computer's ⋯ menu picks the hub at any time.
  Each computer has one Agent access switch there, on for a new one. To add
  one with it off, leave Add it to your mesh off while you connect it, then
  click Add to mesh in the list and turn the switch off there. A computer you
  removed before and connect again comes back with it off. Agents
  work between two computers only while it is on for both, and they can read,
  message and start chats, with no files, terminal or screen access. Remove
  from mesh… (or Leave mesh…) in its ⋯ menu cuts a computer off from all the others, also on
  older agent links; a computer that was off cuts it off when it wakes and
  hears about it, and the removed computer's row names the ones that don't know yet. Its SSH and
  saved connections stay until you remove them in Saved computers. A computer
  whose access was turned off on itself can only be turned on there.
  To change the mesh from a computer that was added to it, check the list there
  once and click Yes, use this mesh. The ⓘ beside Agent access says what the
  switch allows and what removing a computer does.
  Server links link two computers' Ghostex servers directly, with no app
  holding the link (two headless servers, say): run `ghostex computers add
  <code>` on one with the code `ghostex computer-code` prints on the other.
  To connect two computers to each other from a third one connected to both,
  open Settings > Devices, choose Connect two computers… in the ⋯ menu and pick the two (or drag one
  onto the other on the map), then Connect both ways: each is added to the
  other's computers, the same as Connect to another computer on a phone. This
  computer approves each step for you and turns Easy Connect on there when it
  is off; the Ghostex app doesn't have to be open on them. A computer that
  runs an older Ghostex, or Windows added over SSH, first asks once: the line
  says where to approve "Let <this computer> manage <that computer>?". A
  computer this one isn't connected to right now is named, to reconnect it
  first.
  Each computer approves letting the other's agents in, so the other computer
  asks first and then the one you ran it on asks to be linked back; when the
  Ghostex app you approve the first ask in also owns the computer you ran it
  on (you approve that computer's devices from it), that one Approve links
  both ways and no second ask shows (when that computer requires Touch ID or
  your password to approve, Ghostex asks for it first, and without it the
  second ask waits there). Otherwise approve the second ask too,
  where that computer's owner approves (another Ghostex app or a phone). The
  link is approved only in Ghostex on a computer or phone that owns the other
  computer, never in a terminal, so a computer with no owner yet (no Ghostex
  app enrolled and no phone paired) can't approve one: `ghostex computers add`
  says so at once and points to the way that works, connecting it from your
  other computer's Settings > Devices > Connect a Computer with its code (the
  code isn't used up), or pairing your phone with it first. When the computer
  you run it on has no owner yet, the link works one way only until it has one.
  To approve a link on the phone, open Settings > Connection, tap the computer
  that asks, then Approvals, and approve it there when its PIN (words on an
  older version) matches. `ghostex
  computers` names this computer and its server id (the start of its session
  refs; `thisComputer` in `--json`) and lists the links, `ghostex computers access <name> on|off` turns
  their agents' access off or on, and `ghostex computers remove <name>` ends a
  link on both computers; while a link still waits for your approval, remove
  leaves it alone and says so, and `--force` cancels it (its code then stops
  working).
  Only the Ghostex app on a computer, or a phone paired with it, makes its
  pairing codes, approves new phones and computers and removes a paired phone.
  Another of your computers' apps can do it too once it is connected to this
  one: it gets that right by itself. A computer with an older Ghostex, or a
  Windows one added over SSH, asks first: "Let <that computer> manage <this
  computer>?". That card and the app that asks show the same 4-character PIN
  (four key words on an older version), so approve it only when they match.
  When another computer asks for your approval and the app here can't
  give it yet (say you removed that computer from Settings > Devices and added
  it again), its notice names where to approve it and offers "Let <this
  computer> manage <that computer>": that asks that computer once, as above.
  If this app still holds the key of the entry you removed, "Let this Mac
  manage <that computer> again?" shows here too, and approving it lets this
  app approve there again. A phone paired with a computer shows a card when a
  new request waits there; Open takes it to that computer's Approvals. More
  than three such asks from that computer's terminal in 15 minutes are refused
  for 15 minutes (the asking app says so), and the security
  log notes it. The app on a computer can always remove a phone paired with
  it in Settings > Devices, also a phone whose Ghostex app was uninstalled; once
  no phone is left, that app owns the computer again and Connect a Phone shows
  its code. If it says Ghostex's server was started without the app, quit
  Ghostex, run `ghostex server stop`, open Ghostex and remove the phone again.
  If the app here no
  longer counts as you (its key is gone: a new Keychain, a reinstall) and no
  paired phone is left to approve it, reset who owns that computer in your own
  terminal there: stop Ghostex's server with `gxserver stop` (quitting the app
  leaves it running), move `gxserver/auth/security.json` out of Ghostex's state folder
  (`~/.local/state/ghostex` on macOS and Linux), run `sqlite3 <state
  folder>/gxserver/state.db "DELETE FROM remote_paired_devices"` (this unpairs
  every phone and computer paired
  to it), delete the lines with `ghostex-paired:` in `~/.ssh/authorized_keys`,
  then open Ghostex: it starts the server again and its key becomes the owner,
  and you pair your phones and computers again. On a computer without the app,
  that computer's own terminal keeps pairing (as `ghostex computer-code` does)
  until a phone pairs with it. A program running as you there could still make
  itself that computer's owner before you pair a phone (by starting Ghostex's
  server with a first-key value of its own); then use this reset.
  Easy Connect meets the phone on a relay. Relay (Settings > Devices >
  Advanced) picks
  which: Ghostex relay (the default) has phones try Ghostex's own relay first
  and Tailscale's public relays second; Public relays only uses Tailscale's;
  Custom takes the hostname of a relay you run (Tailscale's derper); hover the
  (i) after an option's name for what it does. Phones
  paired earlier keep working whichever you pick, and an up-to-date phone app
  learns the new address on its next connection. When the chosen relay is
  down, the pairing QR and phones use the public relays. Computers that
  connect with an Easy Connect code keep using the public relays.
  On the phone, open Web Preview
  from the machine menu and enter a website address or a port such as `3000`
  immediately, or choose a listening port from the list. The address bar stays
  editable while browsing. The Desktop site button in its toolbar loads the
  page the way a desktop browser would (like Safari's Request Desktop
  Website), and the phone remembers that choice for each site. The list groups Web pages, Development tools,
  Services, and Other ports into collapsible sections; services and unidentified
  ports start collapsed. Search by page title, process, or port. With a computer
  supporting `ghostex ports --json --web`, responding pages show their title,
  HTTP status, and supported favicons. Common-port labels such as Storybook on
  6006 are marked “likely” until identified by the page or process.
  Localhost links in chat, terminals, and browser
  actions open in Web Preview through the connected computer, including their
  path and query, instead of the phone's external browser.
  To copy from a session's terminal on the phone, press and hold a word: it is
  selected, and moving your finger before you let go selects more. Drag the
  handles to adjust it, then choose Copy in the bar that appears (Select All
  selects everything on screen). On iPhone and iPad, a double tap selects a word
  too. To paste, press and hold the terminal and choose Paste. With a keyboard
  attached to an iPhone or iPad, Cmd+V pastes too. Pasting several lines into
  a program that hasn't turned on safe paste first asks "Paste potentially
  unsafe text?", as the desktop does.
  On iPhone and iPad, touching the terminal never brings up the keyboard: not
  a scroll, a tap, a press or the tap that makes a pane active. Tap the keyboard
  button in the bar below the terminal (or the bar's empty space), the Command
  pad's keyboard button, or the round keyboard button where there is no bar or
  pad; with **Hide keyboard on startup** off, the keyboard also comes up once
  when a terminal opens. With a hardware keyboard attached, tapping the terminal
  lets you type into it. On Android, **Settings > Advanced > Soft keyboard**
  decides whether a tap on the terminal brings up the keyboard. Older versions
  of the iPhone app still bring it up on a tap.
  To browse a project's files on the phone, long-press the project and choose
  **Files**, or choose Files from a session's ⋯ menu. It is a read-only browser of
  the whole project: tap folders to open them, search by name across the project,
  or use **Filter by file type** (All files, Markdown, HTML, Excalidraw, Image,
  Video). Recently changed Markdown and HTML files stay at the top. The Files
  menu offers **Refresh** and **Show Hidden Files**, remembered on the phone.
  Markdown and HTML open as pages; other text up to 2 MB opens as numbered
  source. Pictures, binary files and files over 2 MB opened from Files show their
  name, size and why they cannot be previewed, with Copy Full Path and Share….
  Hold a file or folder for **Copy Full Path**; a file also offers **Share…**,
  which fetches a copy from the computer and opens the iPhone's share sheet.
  If Files was opened from an agent session, **Reference in Session** puts the
  file's text into that session's chat draft, or into its terminal input without
  pressing Enter: it is not sent until you send it yourself.
  **Reload** in an open file picks up an agent's latest edit. HTML pages include
  the Agentation annotation tool (the pen button hides it); its copy button puts
  your notes on the phone's clipboard, ready to paste into a session.
  Tapping a link to a file on the computer in a chat or terminal opens it in
  the same reader: Markdown, HTML, text and code files, and pictures (other
  files show their path, copied, since the phone cannot preview them).
  A picture opens at the screen's width and scrolls down like a page; pinch to
  zoom, and double-tap to switch between that and its actual size.

  On iPhone, the terminal's four-square **Command pad** button opens nine keys:
  arrows around Enter, plus Esc, Ctrl+C, Tab and Upload. Upload asks first for
  **Photo Library** or **Choose File**, as **Send & Attach File** in the
  terminal menu does; the round upload button, when the pad is off, asks the
  same. Hold an arrow to repeat it. Hold the round pad button and drag to move
  the pad; let go to snap it to
  the nearer side edge at that height. The phone remembers its place, separately
  for laptop mode. The buttons around the keys open **Keys**, **Agent hotkeys**,
  the **Text editor**, or show and hide the keyboard. While the pad is open,
  only its keyboard button shows and hides the keyboard: touching the terminal
  or the bar below it leaves the keyboard as it is. Keys and Agent hotkeys take
  the keyboard's place; tap their button again to go back. Agent hotkeys is
  dimmed when the session's agent has none; a tap on it then shows "This
  session's agent has no agent hotkeys" beside the pad button for a few seconds
  and opens nothing. If the pad and
  keyboard cannot fit together, opening the pad lowers the keyboard and closing
  it brings the keyboard back; bringing the keyboard up with the pad's keyboard
  button or the Text editor closes the pad instead.
  A layer that leaves no room for the pad has a **Close** button to return to it.
  In **Settings > Keyboard**, Command pad turns the pad button on or off,
  **Pad keys** changes the nine keys, **Extra keys layout** changes the Keys
  layer's two rows and custom actions, and **Agent hotkeys** edits the shortcuts
  for Codex, Claude Code and Pi. **Key vibration** (on by default) turns off the
  short vibration of the pad and layer keys, also when you pick up or drop the
  pad. Tap a modifier for the next key, or hold it to lock it until tapped again;
  closing the pad clears armed modifiers.

  The pad's pen opens a multiline **Text editor** above the keyboard. Return
  adds a new line; the up-arrow puts the draft into the terminal and clears the
  editor, without pressing Enter. With the editor empty, its send button sends
  Enter. Where the open pad has no room beside the editor (a phone held
  sideways), the pad closes and the editor has its own **Close** button, which
  works like the pen. Each session keeps its draft however the editor closes,
  also when the keyboard goes away or you switch sessions, until it is sent;
  drafts are not kept when the app restarts.

  On the iPhone Duo, half folding it like a laptop keeps terminal output above
  the fold, whether or not the keyboard is up. The keyboard, or the Keys or Agent
  layer in its place, sits below; the text editor sits above the fold. The pad
  uses its own saved position in the upper half, reaching below the fold only
  when the upper half cannot fit the open pad. In a chat the transcript and the
  chat box end above the fold as well, the chat box lifting above it while the
  keyboard is up and the lower half staying empty while it is down. Files, the
  Link to pickers, and in Settings the Licences and terminal palette lists run
  on below the fold: a row that scrolls out of the upper half at the fold
  appears at once below it, and no row sits on the fold. The other Settings
  pages, the Sessions list with the Unified list, Notifications and Usage end
  above the fold and leave the lower half empty, as every list does while the
  keyboard is up or its rows fit above the fold; sheets and dialogs keep their
  controls clear of it.

  On the iPhone Duo's inner display, tap **Panes** in a session's header (or in
  its More options) to open the panes stored for how the phone is held
  (upright, across or half folded like a laptop): the session on screen takes
  the first session pane, and Files, Usage and the other pane types come back
  with the divider. A pane that showed another session does not bring it back
  but opens **New pane**, as Panes does when none are stored; panes then open
  once you pick there. Pick another
  session on the same computer (those of the project beside it come first),
  **New terminal in** the project, or **Web
  Preview**, **Files**, **Git Changes**, **Agents**, **Usage** or **Attention**.
  Tap a pane's title to change its type; the last session pane cannot change to
  another type. In a session pane beside another session pane, **Session** in
  that menu opens New pane there: a pick replaces its session, and closing it
  keeps the session. Tap a pane to make it active, drag its title onto the other pane
  to swap them, or drag the divider with the keyboard down to resize them.
  With the keyboard up, tapping from a terminal or a chat into the other pane
  lowers the keyboard. The one exception is the Command pad: while it is open
  over the terminal, tapping the other session pane (a terminal or a chat)
  leaves the keyboard as it was.
  Upright they stack; across and in laptop mode they stand side by side, with
  layouts remembered for each arrangement. A session can show Chat in its pane,
  but only one pane shows Chat at a time; a chat in a pane has a compact chat
  box: the field, then one row with the model, **More actions**, Dictate and
  Send. Note, Attach and Terminal View are under More actions; Copy Report,
  the pill strip and the status line show only in the full chat view. While a chat pane is active and the keyboard is up, the
  terminal's keyboard button stands at its usual place and hides the keyboard.
  Closing a pane, or tapping Panes while two are open, goes
  back to one pane, not closing its session; **New pane** itself closes alone,
  by its close button or Panes, and keeps the panes you had. This holds in every arrangement:
  none opens panes by itself until you tap Panes again, and each keeps its own
  panes for then.
  Files and Git Changes keep the project they were opened for, and Usage keeps
  its computer; Web Preview and Agents follow the selected session's computer.
  Files opens a picked file full screen; Git Changes stays read-only. Agents
  lists sessions and their status; Usage shows the saved, enabled Claude and
  Codex accounts' meters, or says when usage is unavailable rather than showing
  zero. Attention is the same Notifications list: tapping a session row opens it
  beside the list and marks its notifications read on its computer, except its
  failure rows; an **Ended** row opens its sheet with **Remove** and, when
  available, **Restore** instead. A question opens its chat at the question full
  screen, and Back returns to the panes. Folding the phone opens the active pane's
  content full screen; for Agents that is the Sessions list.

  On the same inner display, **Show as tiles** in the Sessions header switches
  from the list to the **session wall** (the side bar offers Show as list and
  Show as tiles when the header is there). Each tile has the session's name,
  agent, status in words and a small preview of its latest terminal lines, or
  **No preview** if they cannot be read. Tap to open the session as from its
  list row, or hold for the same menu. The choice is remembered, but the outer
  display and other phones use the list.

  **Waiting for you** on the phone is a card above the Sessions screen's bottom
  bar that holds the sessions waiting for you, longest wait first, on every
  phone and in every pose of the iPhone Duo. It covers every computer the list
  shows, within its filter. With several waiting, swipe the card left or right
  for the next one ("2 of 4"); swipe it down to tuck it into one line, and tap
  that line to open it again. Tap the card's heading to open its session, or
  answer an approval or a single-choice question right on the card. **Open Live
  page** opens the page a session waits on right there, full screen, and closing
  it brings you back to the list. **Open Question** takes questions
  needing several choices, several answers or written text into the session,
  and **Open Chat** opens a session that needs a written reply. Nothing shows
  when nothing waits.

  The project's **Actions…** menu on the phone lists **Project Actions**, then
  that computer's **Global Actions**, when available; a project with only
  Global Actions still offers the menu. In the Unified list, hold a session and
  choose Actions… for its computer and project instead. A terminal action
  starts there and opens its session; a browser action opens a localhost address
  in Web Preview and another address in the phone's browser. If the computer
  refuses a start, the list shows the action's name and the computer's reason.

  A bottom sheet in chat or the connection setup can be closed by dragging its
  grabber down and letting go far enough down, or flicking it down; a shorter
  drag returns it to its place. Drag the grabber, not the list inside it, to
  close it.

  The phone's **Settings > Licences** lists the open-source software the iPhone
  app includes, with each component's version and licence. Search by name and
  tap a component to read its licence texts in full. The list is bundled with
  the app, so it needs no connection to your computer; a read failure says why
  and offers **Retry**.
- **From another computer**: Settings > Devices > Saved computers > Add a
  computer with SSH details or an Easy Connect code, then Install / Connect
  gxserver on it. When the machine has Ghostex installed too (a package, the
  AppImage or the Mac app), connecting starts whichever Ghostex there is
  newest, so updating Ghostex on that machine is enough; an older one still
  running is replaced without closing its sessions. What you type in that dialog (except the password) stays
  there when Settings closes or the app restarts, until you add the machine or
  press Cancel. Its projects and sessions join your sidebar, a project it
  shares with this computer as one entry with the sessions of both (see
  Several computers as one workspace above for shared projects, handing a
  conversation to another computer and agents across computers; Computers set
  to A tab each gives each computer its own tab instead); its terminals stream into
  the desktop app. Windows,
  Linux, and macOS clients use the connected computer's folders and shell.
  Agents can use a connected machine too: any agent on this computer can
  start, message and read sessions there, and the machine's agents can do the
  same on this computer, while the connection is up (`ghostex computers` lists
  them; agents add `--computer <name>` to `ghostex sessions`, `ghostex agents
  create` and `ghostex coordinator start-thread`). They can start, message,
  read, sleep, wake and close sessions there and install its session resume
  hooks (`ghostex agent-hooks install --all --computer <name>`), nothing else,
  and both computers need Ghostex 10.44 or later. An agent started there from
  another computer gets its missing resume hook installed first, so a
  coordinator's threads on a computer that runs only gxserver report back like
  threads here. Connecting is the permission: an agent that can
  type into a session on the other computer can run commands there, as you
  could. Turn **Agent access** off in the computer’s **•••** menu to stop agents
  on either computer from using the other.
  Files and folders you drop onto a remote terminal or add with its attach
  (paperclip) button are uploaded to that computer first, so the terminal gets
  references the agent there can open.
  Open Code from the view panel's + menu to edit the remote project; if prompted,
  install the editor component first. A remote Mac or Windows computer runs the
  editor its own Ghostex has, so if Code says that computer doesn't have it yet,
  open the VS Code view on that computer once (or update Ghostex there) and retry.
  Folder links in remote chats also browse the remote folder in VS Code.
  A file link in a remote chat opens in Files for any file in the project, not
  only the Docs folders. A link to a text file or a picture outside the project
  (an agent's log, a draft or a diagram in another folder, say) opens in Files
  too, read-only, when that session's own chat links to it: text up to 2 MB,
  pictures up to 12 MB, on Mac, Linux and Windows computers alike. A larger
  file shows "File too big for Files" with an Open in VS Code button, and
  another binary file says so; HTML, SVG and PDF open in a browser at any size
  (see File opening). A link to
  a file on a network share (`\\server\share\…`) doesn't open in Files. When a
  link can't open, Ghostex says why: the file is gone, the computer is offline,
  or it runs an older Ghostex (update Ghostex there). On the phone a chat's
  file link already opens text files and pictures anywhere on the computer in
  the file viewer.
  A remote project's Open Folder (its right-click menu, Quick Access) opens the
  project in the Files view. Open In with VS Code, VS Code Insiders, VSCodium,
  Cursor, Windsurf, Trae or Antigravity opens the remote folder over Remote-SSH,
  and Zed opens it over SSH (not on a native Windows machine); the editor's
  command line tool must be installed. Other apps can only open folders on this
  computer, so they show a warning with Copy Path.
  Remote localhost links open in the built-in Browser through that computer,
  even when ordinary web links are set to open in your external browser.
  A remote project's Browser tab sends only that computer's own addresses
  (localhost, its own name) and private network addresses through it; public
  sites open from this computer, as in any other Browser tab. The computer logo
  at the left of the address bar says which: the remote computer's logo while
  the page goes through it, this computer's logo while it opens from here (so
  github.com in a remote project's tab shows this computer); point at it for
  the computer's name. Sign-ins in a remote project's Browser are saved on this
  computer, one set per remote computer and Browser profile, so they last
  through restarts and dropped connections; sign in once in each computer's
  projects. The Profile button shows whose sign-ins a tab uses: it wears that
  computer's small logo, and its tooltip and menu say "Sign-ins: <computer>".
  A project in another workspace, such as Work, shows that workspace's icon and
  name the same way.
  When a machine cannot connect, its tab's cloud turns red and its list says
  why in one line (hover it for the rest), with Reconnect and Details buttons.
  Details opens the machine in Settings > Devices, where its tile shows a short
  status with a red dot (Setup failed, Can't reach, Sign-in refused) and its
  sheet starts with the whole reason and Reconnect, Reinstall on <machine> (for
  a Ghostex server Ghostex installed there; it replaces it even at the same
  version) and Copy details, for a bug report. Ghostex keeps retrying a
  dropped connection, but a rejected username or password is not retried (so
  the account is not locked out); saving a new SSH password reconnects it.
  A machine you reach through Easy Connect from before 11.1 that the other
  computer turns away shows Pair this computer again and is not retried: on
  the other computer open Settings > Devices and copy its Easy Connect code,
  then paste it into this machine's Easy Connect code (Settings > Devices,
  Edit) and Save, or use Pair in the pair-again notice.
  A computer that asks for a verification code (2FA) on every sign-in can't be
  signed in to by Ghostex itself. On macOS or Linux, open Advanced in the
  machine's Edit dialog and turn on **Reuse an existing SSH connection**, give
  that host `ControlMaster auto` and a `ControlPath` in a folder only you can
  change (for example `~/.ssh/sockets`, `chmod 700`) in your `~/.ssh/config`,
  and sign in once in a terminal with `ssh <user>@<host>`. Ghostex then runs its
  commands and its tunnel over that signed-in connection and never tries a
  login of its own. After the connection closes, sign in in a terminal again;
  the machine says "No SSH connection to <user>@<host> is open" until you do.
  A chat whose computer can't be reached (it is off or asleep, or Tailscale or
  the VPN is down on either computer) says so in a row of the list above the
  chat box, for example "Can't reach Windows PC · last seen 2h ago", with Retry
  and, when opened, what to check; its
  sessions' computer badge in the sidebar turns red. A message you send then
  waits on this computer and goes out by itself when that computer is back,
  even if Ghostex was closed in between; it shows "Will send when Windows PC is
  back" with Cancel, which puts it back in the chat box. After a day it comes
  back to the chat box with a note. On the phone the message waits on another
  of your computers that is connected to the one that is off. If a message gets
  no answer for 10 seconds, Ghostex checks the computer at once and the row
  says it "isn't answering · checking…".
  To update Ghostex on a remote machine without going to its screen, look at
  its tile in Settings > Devices or its tab in the sidebar: a connected machine
  shows the Ghostex version it runs, and when a newer one is out its tab shows
  an arrow and the tile and the tab's right-click menu offer **Update to
  <version>**. It downloads the update with that computer's own updater and
  restarts Ghostex there; its sessions and agents keep running, the progress
  shows on the tile, and the connection comes back by itself. Open the
  machine's tile and turn on **Keep this machine up to date** to have it
  install updates on its own while none of its agents is working. Ghostex must
  be open on that computer (macOS or Windows, also with WSL); a Linux machine
  shows the command that installs the new version with its package manager,
  and **Run in terminal** types it into a terminal there for you to press Enter. From a
  terminal: `ghostex app-update status`, `check`, `install --wait` and
  `auto on|off`, with `--server <profile>` for another computer; on Linux,
  `ghostex app-update restart` quits Ghostex on this computer and opens the
  version a package install just put there. On the
  phone, a computer's card in the Devices list shows an Update button when a
  newer version is out; tap the card, then Ghostex updates, to see the version
  it runs, **Update to <version>** with its progress, and the same **Keep this
  machine up to date** switch. A computer whose Ghostex is too old for this
  says so: update it once on that computer, and from then on it can be
  updated from another device.
  To install or update agent CLIs, agent skills and tools on a remote machine,
  open Settings > Agents or Settings > Integrations and pick the machine in the
  **Machine** dropdown at the top (shown once a remote machine is saved). The
  list then shows that machine's agent CLIs (installed or not, version, update
  available) or its Ghostex CLI, agent skills and Tools, and Install, Update and
  Uninstall run there through its own Ghostex. The dropdown lists this computer
  and the machines connected right now ("Only connected computers shown" at the bottom of
  its list), and a picked machine that disconnects goes back to this computer;
  one whose Ghostex is too old says to update it first. On a remote Mac, Integrations also installs and updates Fast Computer Use and SpaceO, each in its own section (never on Linux or
  Windows). Their
  Accessibility and Screen Recording permissions can only be allowed by someone
  at that Mac, so until then the row says so. The Session resume hooks card
  below the list shows that machine's hooks, with Install all and Uninstall all
  running there, so a computer that runs only gxserver gets its hooks from
  here. Turning agents on and their defaults are set on each computer itself. On the phone, a computer's
  page (tap its card in Devices, then Agents, skills and tools) shows the same
  Agent CLIs and Skills and tools with Install and Update. When that machine
  (or this computer) runs Windows, both pages recommend Developer Mode (Windows
  Settings > System > For developers > Developer Mode): without it Windows
  blocks symbolic links, so Ghostex links hooks and skills with junctions and
  file copies instead. The notice goes away by itself once that machine can
  make symbolic links; its X hides it for good for that machine only.
- **Settings sync**: Settings > Sync keeps your computers' settings the same
  whenever two of them are connected to each other: a Remote machine, Easy
  Connect or Tailscale. Nothing goes through a server, and each computer works
  on its own while apart. Sidebar organization syncs by default: your Spaces
  (names, icons, colours, their order, which projects are in each and in which
  order), project groups, Project or Unified sidebar, Computers,
  Merge copies of the same repository, Worktree sessions, the Spaces switch, Show Ghostex AI on all Spaces, Hide projects
  without sessions, Group working sessions, session parking, Pinned order, the
  Project sidebar's Session order, the Unified sidebar's Moving section, Session order, Group by project, Group
  sessions by tags and project order, and your Session Tags (the tags you made
  and the tag list's order, including where the status entries stand). A change
  shows on your other computers within a minute, without a restart. A project
  one computer doesn't have keeps its place and shows there once you add it.
  The sidebar's width, animations, tooltips, card details and hover buttons,
  and what each window has folded, hidden or filtered stay on each computer.
  The phone follows the same Sidebar organization (while its Settings > Sync >
  Carry settings between computers is on): its sessions list is organized like
  your computers' sidebar, with one list for every computer unless Computers
  is set to A tab each, the Project list's Working and Snoozed sections, the
  Tag As menu's tags and the tag filter, and a change in its Settings >
  Sessions or Sort & Filter reaches your computers within seconds.
  The first sync between two computers makes Spaces with the same name one
  Space, and a deleted Space or a group you Ungroup goes on every computer.
  Turn Sidebar organization off and each computer keeps what it has. Boosts,
  also on by default, keeps your own Boosts, their order and the Boost prompts
  you edited the same everywhere, so typing * in any chat offers them, whichever
  computer its agent runs on; turning Boosts on or off stays on each computer.
  Appearance
  (theme, colours, fonts, the chat's look and the glass; the glass picture or
  video, the interface scale and zoom stay on each computer), Agent defaults
  (the default agent, how new sessions open, the title agent, each
  agent's default model and effort), Sounds and notifications, Keybindings
  (between computers of the same system), Coordinator (coordinator settings
  and your playbook overrides), Agents, Skills
  and Accounts are off by default. Agents keeps which agents are on in
  Settings > Agents, their names, commands and flags, and their order; an
  agent a computer doesn't have shows Not installed here with Install, and
  Install all missing installs them all (nothing installs until you click).
  Skills keeps your own skills in `~/.agents/skills` and the Ghostex skill if
  you installed it; a skill over 512 KB stays on its computer, and a skill
  removed on one computer is put aside in Ghostex's backups folder on the
  others.
  Accounts keeps the Claude and Codex account list (names, numbers, Use this
  account, the sidebar pins) but never the logins: Claude and Codex sign one
  of two computers out when they share a login, so an account that arrives
  shows Sign in on this computer and Ghostex never uses it there until you do.
  Each switch is this computer's own: something syncs between two
  computers when it is on in both. Turning one on never overrides what another
  computer already synced; this computer's values only fill in what nobody
  synced yet. The Ghostex app saves synced settings, so they reach a computer
  while its app is open. When two computers changed the same thing apart, the
  later change wins on both, and the computer whose change lost shows a
  "Changed on …" notice in the middle of the window with Undo (the Sync page lists recent ones too). Your
  computers lists each one with its last sync: Remove stops syncing with it,
  Add back lets it sync again. The Ghostex phone app keeps a copy too and
  passes changes on to each computer it connects to, so two computers that
  never connect to each other still match (phone Settings > Sync > Carry
  settings between computers, on by default); a computer's Settings > Sync
  lists the phone, and Remove stops it there. Sign-ins and secrets never sync.
  To have one computer decide, pick it under Settings > Sync > Main computer
  (the primary; No main computer by default when you have several). It is
  also where your GBots live (see GBots). The pick holds for all your
  computers and phones, and you can make it on any computer or the phone. The Sync
  switches then become the primary's on every computer (the section reads
  What follows <name>), the primary's settings replace the others' for what is
  on (lists such as Spaces are merged, nothing is deleted), and a setting that follows it shows a small computer icon (its tooltip says "From <name>") in Settings on the
  other computers, with one line at the top of the page naming it; the phone
  shows "From <name>" once per page, with "· offline" when it has not synced
  with that computer lately (phone Settings > Sync shows the primary).
  Changing such a setting on another computer changes it on the primary too.
  While the primary is offline the others keep the settings they got from it,
  and those settings are dimmed and read-only there (one line at the top of
  the page says it is offline and when it was last seen)
  until it is back. With No main computer picked, pages with a Sync switch
  (Agents, Accounts, Background model, Coordinators, Autopilot) say to pick
  one. On the main computer, picking another computer in those pages says that
  computer uses this one's settings, with Change them here. A computer that
  starts following the main computer keeps a copy of its own settings:
  Settings > Sync > Backup > Restore puts them back (while it follows, they
  reach the main computer too). A new install starts with every Sync switch
  on; an existing one keeps its switches and Settings > Sync offers Set things
  once (Turn all on or Not now) one time. Autopilot's switch syncs what it
  answers, its limits, GitHub commands and the supervisor model; turning
  Autopilot on, the projects it covers, allowed folders and limit resets stay
  on each computer. Browser Use and Computer Use have nothing to sync: they
  are installs and system permissions on each computer. Settings that belong to one computer (the glass picture or
  video, interface scale and zoom, keyboard shortcuts on another system) and
  sign-ins stay on each computer, and a computer or phone with an older
  Ghostex follows the primary through the switches it has on. With No main
  computer, sync works as described above.
  Settings:
  `syncSpaces` (Sidebar organization, on by default), `syncBoosts` (on by default), `syncAppearance`, `syncAgentDefaults`,
  `syncSoundsAndNotifications`, `syncKeybindings`, `syncCoordinator`,
  `syncAutopilot`, `syncAgents`, `syncSkills`, `syncAccounts` (all on for a
  new install).
- **Export and import settings**: to bring your settings to a computer that
  isn't connected to this one, use Settings > Sync > Export and import. Export
  settings saves a JSON file (named after the computer and the day) with your
  settings and the Ghostex version that wrote it. Secrets, sign-ins and
  settings that belong to one computer stay out: API keys and tokens, the
  Accounts and Devices pages, folders, the glass picture or video, the
  interface scale and zoom, the microphone, automatic folder trust and the
  sync switches. Keyboard shortcuts come along to a computer of the same
  system. What the voice agent reads out (the six Read-out settings) comes
  along too, and only your own import changes it: Import settings in the
  Settings window, or `ghostex settings import` from a terminal outside
  Ghostex. An import an agent runs in its session leaves those six as they are
  and says so. Import settings opens the file and shows how many settings will
  change (Show lists which) before anything is saved; Cancel is the default.
  Settings an older Ghostex doesn't have and values it can't use are skipped
  and counted, and a file that isn't a Ghostex settings export is refused.
  Imported settings apply at once, like any change in Settings. Agents and
  computers without the window use `ghostex settings export <file>` and
  `ghostex settings import <file>` (`--dry-run` lists the changes without
  saving).
- **Web app**: the desktop's sidebar (with its session, group and project
  actions, the Git menu and Quick Access), chat and terminal running in a
  browser and talking to gxserver; remote machines, Settings and the commit
  review stay in the desktop app. It is built from a Ghostex source checkout
  with `cargo xtask start-web` and is not part of the installed app.
- **CLI**: `ghostex attach <selector>` attaches to a session from any terminal,
  including over SSH.
  Settings > Browser Use and Computer Use have the same picker: with another
  computer picked they show its Embedded browser, or its Fast Computer Use and
  SpaceO sections, and their installs run there.

Windows computers accept Android, macOS, and Linux desktop connections over SSH.
Install Ghostex on Windows, enable SSH, and add the Windows address with your
Windows username and the Windows account password (a Microsoft account's
password when you sign in with one; SSH never accepts the Windows Hello PIN).
Turning SSH on in Windows Ghostex installs and starts Windows' OpenSSH Server
feature after one administrator prompt (the first install downloads it from
Windows Update and can take a few minutes); if Windows needs a restart to finish,
or another SSH server is already installed, the message under the button says
what to do. Connecting a phone doesn't need that step first: the phone's code
shows right away, and while SSH is off the approval says that Approve also
installs and starts OpenSSH Server, allows it in the firewall and adds the
phone's key, all after one administrator prompt on the computer. When SSH is
already on, a Windows administrator account still sees one administrator
prompt when a phone is approved (and when it is removed from Paired devices),
because Windows' SSH reads administrators' keys from
`C:\ProgramData\ssh\administrators_authorized_keys`; choose Yes. If the prompt
is declined the phone says so: scan the new code and choose Yes. A phone can't
pair with a Windows computer signed in with a work or school account
(Microsoft Entra ID, shown as `AzureAD\name` by `whoami`): Windows' SSH server
does not let those accounts sign in with a key, so the phone says so when it
scans the code. Use a local account or a personal Microsoft account on that
computer for phone access. When a connection needs Ghostex's background service on Windows
and you are signed in to that computer's desktop, the service starts in your
desktop session, so agents there work as if you had opened Ghostex yourself.
When nobody is signed in, it starts in the background as before, and opening
Ghostex on the desktop later replaces it with one started from the desktop. The administrator prompt can only appear when the background service
runs in your desktop session; if Ghostex says it cannot show it, quit Ghostex
together with its background service and open it again from the Start menu.
Leave Advanced > Windows WSL distribution blank to use the
Windows environment selected in Windows Ghostex: native PowerShell with Windows
folders (the default), or WSL with Linux folders. Enter a distribution name to
use that WSL2 distribution instead. Windows agent CLIs must be installed for native
PowerShell projects. After changing the Windows environment and restarting the
Windows app, reconnect the phone or remote desktop machine to use that environment.
The connecting computer keeps its own local environment: a Linux or macOS client
can work with Windows paths and PowerShell sessions on the connected computer.
Linux stores saved SSH passwords in the desktop keyring; Windows uses Windows
Credential Manager.

Related settings: Settings > Devices (all rows are user-only; open them with
`ghostex settings open --tab remote`) and `keepAwakeAlways` (on by default), which
keeps a machine that must stay reachable from going to sleep by itself.

### Remote screen (off by default)

Remote screen lets your other computers and your phone see and control this
computer's whole screen, not only Ghostex. It is off until you turn on Allow
remote screen in Settings > Devices > Remote screen. With it on, the same
section shows whether this computer can capture its screen (on Linux with GNOME
or KDE the desktop asks for screen sharing once, and Reset permission makes it
ask again), Picture while things move (how viewers see this screen while you
scroll or move a window: Sharp keeps text readable at up to 15 frames a second,
Balanced, the default, shows up to 60 on a fast connection and 30 on a slower
one, Smooth always up to 60 but text can turn blocky on a slow connection;
typing and small changes always show at once), Sound
(viewers can hear this computer, on by default), Phone microphone (off by
default; lets a viewer talk into this computer), Clipboard on phones (off by
default; the phone shows the text and asks each time; your other computers can
always copy and paste), File transfers (viewers can send and download files, on
by default), Allow agents to use this screen (off by default), Opened from a
notification (on a Mac; That window by default, or Whole screen), Lock this
computer when sharing ends (off by default) and the devices you always allow,
each with Remove. Those rows hide while Remote screen is off.

You don't have to be at a computer to turn its Remote screen on. While another
of your computers is connected and has Remote screen off, its card in
Settings > Devices and its dialog there show Turn on (Turn on Remote
screen on the card); click it and that computer switches it on, and Open screen
takes its place. From a terminal, `ghostex screen enable` turns it on for this
computer and `ghostex screen enable --computer <name>` for a connected one
(`disable` turns it off). Only you can do this, from the Ghostex app or your
own terminal or SSH: agents, Ghostex terminal panes and phones can't, and the
computer adds it to its security log and notifies you. Agent screen control
stays off until you turn it on there. Both computers need a Ghostex new enough
to have Turn on, and a Linux or Windows computer needs a version newer than
13.6.0 to share its screen.

To open another computer's screen, that computer must be connected and have
Remote screen on. Click the Remote screen button on the rail (the monitor
icon; pinned by default and shown while another computer is saved; ⋯ on the
rail pins it again): it lists the computers whose screen you can open, the
ones that are off there with Turn on, and Configure for Remote screen's
settings. With Settings > Sidebar > Computers set to A tab each, click
its tile in the sidebar while you are on it: its card
opens with Open screen on top (Turn on Remote screen while it is off there, and
the tile's tooltip says "screen available" while it is on). Open screen is also
in the tile's right-click menu, in its dialog in Settings > Devices, and
"Open screen: <name>" in Quick Access. In a chat that runs on another computer,
the monitor button above the chat box, right after the project and branch, opens
that computer's screen too. In a chat over a computer link, the project and
computer icon stay visible and the monitor button opens computer setup.
The screen opens in its own window. The first time a
device asks, the computer being viewed shows "Allow screen control?" with
Decline, Allow once and Always allow; the viewer waits for the answer (about a
minute). An allowed device sees and controls the screen. Several devices can
watch and control at the same time, and closing one leaves the others open.
When you end a session on the phone you can also lock the computer, and Lock
this computer when sharing ends does it every time the last viewer leaves.
While the computer you view is locked, its window says so above the screen
until someone unlocks it. While someone uses this computer's screen, a thin bar
across the top of the Ghostex window says who and which display or window they
see, with Stop sharing, which ends it for everyone at once, and Mute while a
viewer uses the microphone. Turning Remote screen off also stops sharing.

The window's top bar has the computer's name, how long it takes to answer (a
green dot, amber when it is slow, red when it is not connected) and, from left
to right: copy a screenshot of its whole screen at full size, ready to paste
into a chat; Send keys,
for the ones your own computer catches first (Alt+Tab, the Super or Windows
key, Cmd+Space, locking a Mac or Linux computer; Windows takes neither that nor
Ctrl+Alt+Del from another computer); Actual size, which shows the screen at full size instead of fitting the window (move
the mouse to an edge to see more of it); Picture while things move (the
sliders icon), which sets Sharp, Balanced or Smooth on that computer for
everyone watching it; Displays, when it has more than one;
Files; the speaker and its volume; and Full screen. In full screen the bar
hides, and comes back while the mouse is at the top edge. Files opens that
computer's shared folder beside the screen: click a file to save it to your
Downloads (your home folder when there is none), and use Send files, or drop files there, to send yours. An older
Ghostex on that computer shows fewer of these.

You can hear the computer you view. Sound starts off: click the speaker in the
window's top bar, and set the volume beside it (on the
phone, tap the speaker at the bottom right and use the volume keys). Your
choice is remembered on that device. The other computer also keeps playing
through its own speakers, and nothing is captured while nobody listens. While
someone listens, the bar on the computer being viewed says "Your screen and
sound are shared with" the device. To never share sound, turn off Sound on that
computer in Settings > Devices > Remote screen; it stops at once for whoever is
watching. No speaker shows when that computer's Ghostex is too old for sound,
its Sound is off, or it is Linux without PulseAudio or PipeWire installed.

You can also talk into the computer from your phone, for example into a call or
a dictation app there. Turn on Phone microphone in Settings > Devices > Remote
screen on that computer. On a Mac, click Install beside Ghostex Microphone: it
asks for your password and sound stops for a moment. Linux needs nothing more;
on Windows, install a virtual microphone such as VB-CABLE. On the phone, hold to
talk, or turn on Keep on. On a Mac the computer switches to Ghostex Microphone
while you talk and back afterwards; if an app doesn't follow that, pick Ghostex
Microphone in the app. Remove, in the same place, takes it off the Mac again;
deleting Ghostex alone leaves it installed.

On a Mac, when an agent adds a to-do for a step in another window on this
computer (`ghostex needs-you add "<what to do>" --window <id or app>`), tapping
its notification on your phone shows a picture of only that window, and you can
open it live with the rest of the screen hidden. Choose Whole screen under
Opened from a notification (`remoteScreenNotificationTarget`) to see everything,
zoomed to that window. If the window is gone, the phone says so and offers the
chat. Approvals and questions inside Ghostex keep opening the chat.

While the picture is behind, the viewer waits with clicks and typing until it
catches up. On the phone, tap the computer you are on in the computer strip for
its card with Open screen, or open a computer's page and tap Open screen. A tap
clicks without opening the phone's keyboard (its own button opens it), press and
hold is a right click, two fingers scroll, and pinching zooms.

When a screen can't open, or opens without mouse and keyboard, its window (and
the phone) says why and what to do on that computer. On a Mac, drag
GhostexScreen from the floating window into Screen & System Audio Recording,
then Accessibility (called Device Control and Data Access on macOS 27) for
control. The guide skips permissions already on and opens the next list
automatically. If a switch looks on after an update but the guide still asks,
select the old GhostexScreen entry, click minus and drag in the new icon.
Leave the viewer open while you do this. It resumes automatically. Reopen the
guide in Ghostex under Settings > Devices > Remote screen > Set up permissions.
On macOS 15 and later, macOS asks at the Mac about once a month whether
GhostexScreen may keep recording the screen; nobody far away can answer it, so
if a screen opened from another room shows no picture, someone at the Mac has
to click Allow.

While someone watches a computer, it keeps its display on and stops it from
locking by itself (on Sway the screen still locks), so a person who only talks
into it or watches an agent from another room is not locked out; when the last
viewer leaves, the computer's own display and lock timers apply again. On a
Mac, opening the screen also wakes a sleeping display. A computer that is
already locked stays locked: the phone cannot type its password. To use it from
far away without that, turn on Keep the screen from locking (Settings > Power &
Sleep > Power); then anyone at the computer can use it too. A Mac cannot share
a display that is asleep or behind a closed lid; leave recording permission
alone if it is already on. With the lid closed, it shares in Keep Awake's
closed-lid mode (below), or in clamshell mode with power, an external screen,
keyboard and mouse connected. If the screen helper itself fails, retry and use
Copy fix steps if it fails again.

When the link to a phone drops, the computer lets go of any keys or mouse button
that phone was holding, and the phone says so while it reconnects. When sharing
stops on the computer, the phone shows why. On a Mac, the phone opens the
display you last looked at.

On Linux, the computer needs a signed-in
desktop. GNOME, KDE and similar desktops also need PipeWire and their desktop
portal, and someone there allows the screen sharing dialog the first time;
Hyprland, Sway and X11 ask nothing. Copy fix steps copies the steps
with the details, ready to paste to an agent on that computer or into Send Bug /
Feedback. Each failed start is logged on the computer being viewed (`ghostex
logs --file remote-screen-connect.jsonl`).

Related settings and commands: `remoteScreenEnabled`, `remoteScreenQuality`,
`remoteScreenSound`, `remoteScreenMic`, `remoteScreenClipboard`,
`remoteScreenFileTransfer`, `remoteScreenNotificationTarget`,
`remoteScreenLockOnEnd`, `remoteScreenAgentAccess`;
`ghostex screen enable|disable [--computer <name>]`,
`ghostex screen status`, `ghostex screen stop`,
`ghostex screen open --machine <id>`, and, with agent access on, `ghostex screen
displays`, `screenshot`, `wait`, `click`, `type`, `key` and `scroll`.

## Claude cloud sessions (Claude Code on the web, in the sidebar)

A Claude cloud session runs on Claude's own computers (Claude Code on the web)
instead of this computer, so it keeps going when the computer sleeps, and still
has its row in the sidebar. Pick **Claude (cloud)** (the orange cloud) in a
project header's chat menu (or a new chat's agent list) and choose the Claude account it runs on. It opens in Chat View
(its terminal runs behind it): type the task in the chat box and send it, and the
session starts on claude.ai from the project's GitHub repository on a new
`claude/…` branch. On the computer the chat pane then shows the session's own
claude.ai page, signed in as the session's account, where you read and answer
Claude and type follow-ups in claude.ai's own message box; the web page shows its
terminal instead. On the phone, tapping the row opens the session's claude.ai
page, and **Open Terminal** in its long-press menu shows the conversation in its
terminal. Until its task is sent you can move the session to another saved
Claude account (the header's **Cloud** menu > **Account**, or the row's **Switch
Account**); once it starts on claude.ai the account is final for that session:
its usage, follow-ups and Bring to this computer all stay on it. The account
menu highlights the account of the project's last cloud session first. The row always sits under the
project of the repository's main folder, even when started from a worktree.

- **The Cloud button**: while the work area shows a cloud session, the header
  has a **Cloud** button whose menu holds only cloud actions: **Show Terminal**
  (and back to the chat or claude.ai page), **Open on claude.ai**, **Copy
  claude.ai Link**, **Account** (which saved Claude account it runs on, pickable
  until it starts), **Start a Copy on Another Account…** while its account is out
  of usage, and **Bring to This Computer**.
- **The row**: it starts with the orange cloud of the Claude (cloud) agent; hover
  its title for the account, branch and latest status. Clicking it opens the session, whose chat pane is its
  claude.ai page; the row's menu has **Open on claude.ai** (the page in Ghostex's
  Browser) and **Copy > claude.ai Link**. The row shows working (orange), needs you (blue) and Done
  like any session, read from claude.ai every few seconds whether or not the page
  is open; when Claude needs you, its status and notification say what it asks
  for ("Needs you: paste the ticket's title and description"). What reaches
  GitHub ("Pushed 3 commits to claude/…", "Pull request #12 opened") shows there
  too, with a blue dot and a notification.
- **Its terminal**: shows the conversation (your messages and Claude's replies,
  including a question it asks with options) and what Claude needs (open it with
  **Cloud** > **Show Terminal**). Type a reply
  or follow-up and press Enter to send it. A question with options or a
  permission request can only be answered on the claude.ai page; the terminal
  says so. A message sent to the session from its chat or with `ghostex agents
  send` goes to claude.ai the same way, and one sent before the session has its
  task starts it with that task.
- **Close keeps it, asleep**: Close on a cloud row that is running on claude.ai
  (from the row, its tab, a project's Close Inactive, or the phone) puts it to
  sleep instead, because the session goes on running there; the row stays with
  its cloud icon and still opens the page. Close it again while it is asleep to
  take it off the list. `ghostex kill` (and the phone's Kill Session) still
  closes it straight away.
- **Signing in**: each Claude account has its own claude.ai sign-in in Ghostex,
  kept in its own Browser profile and used for its cloud pages and the Claude
  view (Google sign-in works there too). The first time a row needs it, the page says "Sign in
  to claude.ai as <email> to see this session"; or sign in ahead of time from
  Settings > Accounts > the account > claude.ai in Ghostex: Settings steps aside
  while claude.ai's login is open, a **Back to Settings** button at the bottom
  right brings it back on that account, and a spinner beside the button waits
  until the account shows as signed in. If a page is signed in as someone else,
  it says so with a **Sign in as <account>** button; nothing is signed out until
  you click it.
- **Out of usage**: when the session's account hits a limit, the row and page say
  so with the reset time ("Work hit its 5h limit · resumes 4:10 pm") and offer
  **Start a copy on another account**: a new cloud session carries on from the
  same branch with a summary of the task, and the original stays where it is.
- **Right-click a cloud row > claude.ai**: **Open on claude.ai**, **Bring to This Computer**
  (continues it here in a new worktree with `claude --teleport`; the new local row
  takes over and the cloud row parks) and, while its account is out of usage,
  **Start a Copy on Another Account…**.
- **Needs**: Claude Code signed in with claude.ai (Pro, Max, Team or
  Enterprise; not an API key), the repository on GitHub with Claude's GitHub app,
  and a cloud environment set up on claude.ai for that account. Cloud sessions
  count against your Claude plan's limits. The first time a page needs it, sign
  in to claude.ai as the session's account right in the pane (or ahead of time in
  Settings > Accounts); Ghostex keeps that sign-in for the account.

CLI: `ghostex create-agent claude-cloud --project-id <id> --prompt "<task>"`,
`ghostex claude-cloud status <session>`, `ghostex claude-cloud send <session>
<message>`, `ghostex claude-cloud bring-back <session>`.

## Cloud Boxes (sessions on a machine in the cloud)

A Cloud Box is a Linux machine on your own Instabox (instabox.sh) or Boat
(boat.dev) account that runs a Ghostex session: the agent works there, not on
this computer, and keeps working when this computer sleeps. Ghostex never
bills; your provider account does. Cloud Boxes is a built-in extension, off by
default (Settings > Extensions > Staff picks, `cloudBoxesEnabled`); it stays on
for anyone who had already set up a Cloud Box or provider. Its Settings page is
in the sidebar only while it is on; turning it off hides it everywhere and keeps
your boxes and settings. The Cloud Box
choice in a new chat's setup bar shows once you've connected a provider
(or made a box), so it stays out of the way until you use Cloud Boxes.

- **Connect a provider**: Settings > Cloud Boxes > Providers. Instabox's
  Connect signs in in your browser. Boat's Connect asks for your Boat email,
  opens Boat's page and shows a 6-digit code to type there. Paste Key takes an
  API key instead. Free plans and trials work; Settings shows their limits
  (Instabox free: one box at a time, and a paused or stopped one counts, so
  delete it in Your boxes to start another; a box that failed before Instabox
  made it doesn't count. Boat trial: boxes stop after 2 hours). When Instabox
  says its limit is reached, the message names the sandbox holding the slot:
  delete a Ghostex box in Your boxes, or one made outside Ghostex at
  dashboard.instabox.sh or with `instabox rm <name>`.
- **Start one**: in a new chat pick Cloud Box in the setup bar's where part
  (Option+W); the choice is
  remembered per project. The bar's last part then picks what the box starts from:
  a snapshot (★ is the project's Default), a Blank box, or a running box to
  reuse (the chat gets its own worktree there), plus the provider and size
  with their price per hour. Nothing starts or bills until you send the first
  message; it waits with a progress card while the box starts, fetches the
  code and starts the agent, then the chat opens on the box. The box chip in
  the session's header shows its state, running time and about-$ cost; its
  menu has Open terminal, Save as snapshot, Update snapshot, Pull branch, Open
  PR, Stop and Delete. Cloud sessions sit in their project in the sidebar with
  a cloud badge whose dot shows the box's state (blue starting, green running,
  amber idle, grey paused or stopped, red failed); the sidebar menu's Sort &
  Filter > Cloud Box Sessions shows only them. Each box session works on its own new branch, cut from the
  latest base branch and named from the first message; pictures attached to
  that message go to the box with it. The agent pushes the branch (a GitHub
  login saved in the project's snapshot lets it; a private repository needs
  that login to be fetched at all, and a box without one says so), and Pull branch brings it to
  this computer as a worktree of the project (an existing worktree of that
  branch is brought up to date).
- **Set up cloud box**: Settings > Projects > Cloud box opens a new chat on a
  blank box with a setup prompt (install the project, run its tests, write
  `.ghostex/cloud-setup.sh`, sign in to GitHub with you). Check it, press
  Enter, and when it's done use Save as snapshot on the box chip so new boxes
  start ready.
- **Snapshots**: a project's snapshot holds its tools and caches, so a box
  starts ready; the code is always fetched fresh. Settings > Projects > Cloud
  box lists them: the Default (★) is what new boxes start from, Update saves a
  running box of the project as the new Default (the old one stays as Previous
  for 7 days), Make Default and Delete. The same section picks the provider
  and size (an Instabox box has one fixed size, 4 CPU · 8 GB), and **Send to the box**: tick the project's `.env` files and name
  variables; their values are read from this computer whenever a box starts
  and never saved in a snapshot.
- **Agent logins for boxes**: Settings > Cloud Boxes. Allow on Cloud Boxes for
  a Claude account approves a one-year box token once in your browser, so
  Claude on this computer stays signed in (claude.ai connectors and Remote
  Control don't work on a box). A Codex account is allowed as it is: each box
  gets a fresh copy of its login and sends refreshed sign-ins back. Logins and
  the secrets you send wait on the box in a private folder that only the box's
  user can read and that no snapshot saves; this works on Instabox too, whose
  boxes run Ghostex as an ordinary user rather than root.
- **Cost and stopping**: Settings > Cloud Boxes shows this month's spend per
  provider and in total. The Monthly cap warns at 80% and starts no new box at
  100%; running boxes keep running. A box with no agent working and no
  terminal open pauses (Instabox) or stops (Boat) after 15 minutes; opening its
  session shows the last transcript without waking it, and sending a message
  wakes it. When every session on a box is archived it stops, and is deleted
  after 7 days unless it has unpushed work. Your boxes lists every box with
  Stop and Delete (a box with unpushed work asks before Delete Anyway). A box
  that fails while it starts Ghostex is stopped at its provider, so it doesn't
  keep billing for running time: it shows failed with the reason (its disk is
  kept, and a stopped Instabox box still counts toward the plan's box limit),
  sending a message (on your computer or phone) tries the start again, and
  Delete removes it. If Ghostex can't stop it, the reason says so and to
  delete it. A box that was already running sessions when a start failed is
  left running for them, and the reason says so. A box answers only your own
  paired devices and the computer that made it: it turns on its Easy Connect
  with exactly those in one step, never open to anyone else. A device you
  unpair is taken off your running boxes at once (a box that can't be reached
  then, or is stopped, drops it the next time it starts). The computer reaches
  its boxes with keys made only for them (not the key it uses for anything
  else), which are replaced once its last box is deleted.
- **From your phone**: cloud sessions sit in their project on the phone too,
  with the same cloud badge, and open in chat without waking the box; sending
  a message wakes it. The box pill under a cloud chat's header shows its
  running time and about-$ cost; long-press it (or the session's row) for
  Stop, Pull branch, Open PR and Delete. A project's agent menu starts with
  Where: This computer or Cloud Box, remembered per project like the new-chat
  bar. Start boxes from your phone keeps what a phone needs on your paired
  phones, so while this computer is off the agent menu offers Start Claude (or
  Codex) on a Cloud Box…, which starts a box from the project's Default
  snapshot (not once this month's spend the computer last saw reached the
  monthly cap), and the phone can chat with, wake, stop and delete boxes.
  Connecting providers, the first snapshot and picking secrets stay on the
  computer.
- **More providers (agentbox)**: under Advanced on Settings > Cloud Boxes,
  boxes run through agentbox, a free open-source command line tool
  (https://github.com/madarco/agentbox), on this computer with Docker, on
  Hetzner, Vercel, Daytona, E2B or DigitalOcean, or on your own server over
  SSH (macOS and Linux; on Windows, use Ghostex inside WSL). "Set It Up for Me"
  starts an agent that installs agentbox and sets up the providers you want,
  asking before anything that costs money; or Install agentbox, then Set Up for
  Docker, or Log In and Prepare for a cloud; Add Server registers your own
  server. Pick a box under More providers in a new chat's Cloud Box pick (the setup bar's last part, Option+B),
  or choose **Run in a Box** in a project header's chat menu; right-click a box session for Open Box Web App,
  Open Box Screen, Stop Box and Destroy Box. Cloud agentbox boxes bill while
  they exist.

Related settings: `cloudBoxesEnabled` (off by default),
`cloudBoxesMonthlyCapUsd` (0 = no cap), `cloudBoxesIdleStopMinutes` (default
15), `cloudBoxesDeleteStoppedAfterDays` (default 7),
`cloudBoxesPhoneStartEnabled` (default off), `agentboxDefaultLocation` (where
new agentbox threads run unless you pick another place; default `local`). CLI:
`ghostex cloud providers`, `ghostex cloud list`, `ghostex cloud spend`,
`ghostex cloud attach <box-id> <project-id> <session-id>` (a box session's
terminal in any terminal; the ids are the box's own, from `ghostex cloud show`),
`ghostex agentbox status`, `ghostex agentbox list`,
`ghostex create-agent <agent> --project-id <id> --run-on docker`.

## Ghostex Collab (share a chat through a link)

Ghostex Collab shares one chat with someone through a link that opens it in their browser: no app, no account. Collab is an extension: the Ghostex you download doesn't contain it until you install it. Install it in Settings > Extensions (Built-in, Sharing, Collab, Install); installing downloads the Collab component. Until then, Share in the ⋯ menu of a chat's header (pin it there to keep it in the header; on the phone, the Share pill) opens a popover that says Collab isn't installed, with Install right there: it shows the download's progress and then Ready to share. Don't show Share in that popover hides Share until you install Collab (Settings > Extensions, Collab, Show Share in chats brings it back). Settings > Shared Chats appears once it is installed. Uninstall, in Settings > Extensions or Settings > Shared Chats, never asks: it ends every share and removes Collab from the computer. When an app update brings a newer Collab, Settings > Updates and the Updates menu offer it. Then choose Share in the ⋯ menu of a chat's header (on the phone, the Share pill above the chat box) and press Create link: the popover's band turns to Live and shows the link (`https://share.ghostex.dev/s/…/#…`) and an eight-digit code to give with it, each with Copy. Before Create link, the Link lasts chip picks how long this link lives (and becomes the default for new links). The person who opens the link types their name and the code, and then follows the chat live (the agent's replies, tool rows and cards as you see them) and can write in it and paste pictures; everyone in the chat sees who is watching and who is typing. You get a notification when someone joins, and the popover lists who is watching, with Remove.

Your own Create link, Show (to see a link and code again later) and turning on Send for a chat just happen. When an agent asks for one of these, an Approve card shows first, on your computer and your phone, and nothing happens until you click Approve (with Settings > Permissions' switch on, Touch ID, Windows Hello or your password first). Each guest message in Ask me waits for your Send. Turning Collab off, Stop sharing, Remove and Decline never ask.

What their message does is up to you, per chat, under Guest messages in the Share popover: Ask me (the default) holds it as a "Message from <name>" row in the list above your chat box, with their whole message as plain text (Show N more lines for a long one), Decline, Edit (puts it in your chat box to change and send yourself) and Send (click the row for its pictures and any form answers); while they type, "<name> is typing…" shows inside your chat box; Send, turned on for one chat, passes their messages straight to the agent; View only turns their chat box off. A guest's message always reaches the agent labelled with their name. A guest can answer the agent's questions (its forms, quick picks and Live pages); their answers go to the chat the same way their messages do, so under Ask me they wait for you too. A guest can never answer permission prompts, stop the agent, change its model, or see any other chat, file, terminal or setting: Ghostex only lets their link reach that one chat, and only the pictures, pages and HTML files that chat shows or that they sent themselves; any other file stays on your computer.

A link ends after an hour by default (Settings > Shared Chats, or the Link lasts chip in the Share popover, sets 1 hour, 4 hours, 24 hours or Until I stop it for new links). Until I stop it makes a link that never runs out, and the popover says it stays live until you stop it. Stop sharing ends a link at once (it asks first and names who gets disconnected), as does deleting the chat; sharing again makes a new link. When a guest's message waits for you, the popover says so and Review next to their name takes you to its card above the chat box. A guest always needs the code. Remove next to a guest's name closes their page and keeps that browser out of the chat. Settings > Shared Chats also sets Your name (what guests see for you), what new shares start with (Ask me or View only, and how long the link lasts), lists every chat shared right now with Stop sharing and Stop all, and keeps the Guest messages log (Open log shows it): every message guests sent and what you did with it, and who joined, left or was removed. Uninstalling Collab ends every share. The phone has the same Share sheet, cards and Settings › Shared Chats for each computer. The chat runs on your computer, so a guest can only follow it while your computer is on and Ghostex is running.

The link's traffic goes through Ghostex's share relay, locked end to end with the key after the `#` in the link, so the relay can't read the chat. The relay also serves the page your guest opens, and that page reads the key, so each Ghostex version trusts one exact page: before sharing, Ghostex downloads the page from the relay and checks every file against the version it was built with, and again every hour; if the relay serves anything else, sharing pauses and Settings > Shared Chats says why. The page also checks its own code before it runs. What this can't prove is the page one guest's browser got: a relay that served the right page to your computer and a changed one to a guest would not be caught. The relay's address can't be changed from Ghostex's settings or API.

## Share Links (Live pages and local ports)

Ghostex lets you share a Live page or a local development port through a public HTTPS link straight from your computer, using a built-in OpenTunnel tunnel (blind end-to-end TLS: the relay only routes by TLS hostname and never sees HTTP plaintext or cookies). Open **Settings > Share Links** (under Connections, beside Devices, Sync and Shared Chats) to turn sharing on or off, set a custom self-hosted OpenTunnel relay URL (`OPENTUNNEL_API`), choose the default link expiry (1 hour, 24 hours, 7 days, or Until stopped; default 24 hours) and whether new links ask for a 6-digit passcode (off by default), and manage active share links with Copy, Stop, and Stop all. Turning Sharing off stops every active share link immediately.

To share a Live page, open its **⋯** menu in the floating page window or at the top right of its Live page card in the chat (on the phone, the page card's or page sheet's **⋯** menu) and choose **Share link…**. Pick an expiry and optional passcode, then press **Create share link**. On the desktop the popover closes right away and a **Creating share link** row shows at the bottom of the sidebar while the link is made; when it is ready a **Share link ready** notice offers **Copy link** (and shows the passcode, if any), and if it could not be made the row says why on hover, with **Retry** and **Dismiss**. Opening the popover again shows the active link with Copy and Stop sharing. Export page stays right alongside it whenever you want a downloadable standalone HTML file instead. Anyone with a shared Live page link can view the page and answer its open questions directly in their browser: they enter their name once (required) and send their answers, which arrive back in the posting session labeled with their name and clearly marked to the agent as outside input. The page also pings in your Inbox with **Answered by <name>**, and you can still answer or override the questions yourself at any time. Multiple visitors can each submit their own labeled answers.

To share a local server port, open **Dev servers** on desktop (or **Pages & ports** on your phone) and press **Share** on a detected local port. Each share runs behind its own isolated local proxy bound only to that one page or that one port: every other path (including `/api/*` and other pages) returns 404, and Ghostex blocks sharing its own server port, SSH, databases, and sensitive local services. Passcode-protected links set an HttpOnly cookie after unlocking and lock out repeated wrong guesses; expired links return 410 Gone, and **Stop sharing** tears down the tunnel route immediately. Creating a share link always requires an explicit click from you (agents cannot create public share links on their own).

## Ghostex Apps (beta, off by default)

Ghostex Apps lets you ask an agent for an app, a dashboard, a tracker or a presentation you will keep: the agent builds it as one HTML file, with an icon it draws, and the chat shows it as a card that opens it like a Live page. Unlike a Live page, an app keeps its address and its saved data when the agent updates it (the agent publishes the same file again and you get its newest version), and it is never deleted on its own. It is a Beta built-in extension, off by default: turn it on in Settings > Extensions (Built-in, Ghostex Apps). Only you can turn it on, and while it is off agents are not told about it, `ghostex app` only says it is off, and apps don't open; your apps and their data are kept. An app starts like a web page: it can show things and keep its own data on your computer, and nothing else. Anything more, such as sending a message to the chat that made it, it has to name in its file, and it can only use it once you allow it. Agents read how to build one with `ghostex app guide`, publish with `ghostex app show <app.html>`, and list them with `ghostex app list`. Settings key: `ghostexAppsEnabled`.

## Activity log (Settings > Permissions)

Ghostex keeps an activity log of every sensitive action on your computer: pairing a phone (and failed pairing attempts), showing a pairing code, Easy Connect changes (on or off, its allow-list, ports and relay), sharing a chat in Collab or changing how a share works, letting a connected computer's agents in, Autopilot answering an approval or being allowed to do more, adding a GBot, turning a GBot's Bot API on or off or giving it a new key, and a playbook, skill or agent command arriving by settings sync. Each entry says what happened, who asked (this computer's app or an agent, naming the session it says it runs in, a paired phone, another computer, Autopilot), when, and how it ended. An approval request also gets a line for how it ended: approved (and whether in the Ghostex app, on a paired phone or with the CLI), expired, replaced by a newer request, or withdrawn because the session that asked was closed; these lines stay in the log and don't ring the bell. Each one also shows in the notification bell and as a notification on your paired phones, so you see it when it happens; clicking it opens Settings > Permissions.

Below what agents may do, Settings > Permissions has the approval parts (they were a Security page before; `ghostex settings open --tab security` still opens them). Approvals for this computer: Approve with, One click or Touch ID or password (see Approvals below). What still asks: the short list of what asks for an Approve on this computer, with the line that everything else works without asking and your own clicks never ask. Ghostex in permission prompts (macOS and Windows, see below). Activity log: an "Activity log" row that says how many entries there are and whether the log is intact; Open log shows the log, newest first, in a window over the page, and a Check this was you row in the bell opens it there. Every entry is chained to the one before it, so if something edits or removes an entry after Ghostex wrote it, the page says "The activity log was changed" and where, under the row. `ghostex security log` shows the same list in a terminal (`--last <n>`, `--json`) and exits with code 2 when the log was changed.

Settings that are account or pairing state, or hold a key or token (the Devices and Accounts pages), aren't written through `ghostex settings`: change them in Settings. Easy Connect serves only SSH and Ghostex itself, never other ports. Private file links never open keys (such as `~/.ssh`), Ghostex's own data, or a project's hidden files like `.env`.

After updating to 11.1, Ghostex shows a one-time notice: Ghostex went through a big security audit and every phone and computer now gets its own key, so each one pairs once. The notice lists your devices, one row each, with a status (Needs pairing, Waiting for you, Paired, Nothing to do); click one to pair it. A phone on Easy Connect: its page shows the Easy Connect code (scan it, or Copy Easy Connect code and paste it on the phone), then the phone's 4-character PIN to approve (three words on a phone app that doesn't show a PIN yet). A phone that signs in over Tailscale, your network or SSH: open Ghostex on it, then approve its PIN or words. A computer on Easy Connect: on that computer open Settings > Devices > Easy Connect > Show QR > Copy Easy Connect code, paste it on the computer's page here, and approve it there when its PIN matches. Computers you reach over SSH need nothing. Remind me later brings the notice back tomorrow (twice at most); Settings > Devices keeps a Pair again line, counting only devices that still need pairing again, until every one is done. An old pairing that needs nothing (never used, an older pairing of the same phone, or a phone that now signs in over Tailscale or SSH) shows Not needed and isn't counted; Forget on its row (then Forget again to confirm) takes it off the notice without unpairing anything. Phones you already removed don't show at all.

## Ghostex in permission prompts (Ghostex Server, Ghostex Sessions)

macOS and Windows ask about two of Ghostex's helpers by name. **Ghostex Server** is Ghostex's background service: it opens your project folders and serves your phone and other computers, so macOS may ask whether it can read Documents, Desktop or Downloads or reach your local network, and Windows Firewall may ask to let it accept connections. **Ghostex Sessions** keeps your terminals and agents running, even while the app is closed. On a Mac, anything run in a session (an agent, a script, a browser) asks through it, so macOS names Ghostex Sessions when that program wants a folder, the local network, another app (App Management) or anything else; allow it when you expect that program to need it. Both are signed by Ghostex's developer and show the Ghostex icon on a Mac. On Windows they are gxserver.exe and wmx.exe, described as Ghostex Server and Ghostex Sessions; ghostex.exe, the command line, is the same program as gxserver.exe.

Rows named zmx or gxserver in System Settings > Privacy & Security are left over from Ghostex before 10.46, when the helpers became these two apps; they can be removed. Keep Awake (closed lid) and Remote Login (pairing over SSH) ask for an administrator password in a dialog that names Ghostex, with a line saying what it is for. Settings > Permissions has the same explanation under Ghostex in permission prompts.

## Approvals (only at the door)

Ghostex asks only when something could let someone new in, and then with one Approve / Deny card: a new phone or computer asking to pair (compare the 4-character PIN it shows, or three words on a phone app that doesn't show a PIN yet), each message a Collab guest sends in Ask me mode, and, when an agent asks, turning on Easy Connect (once), letting a device into it, making a Collab share or showing its link again, and turning on Send for a share. Your own clicks in Ghostex never ask. Everything else just works, for you and your agents: connecting your computers, every setting, GBots, Autopilot, Cloud Boxes, teams, extensions, secret providers and starting an agent with Full permissions. Agents can't approve a card or answer a secret request. The card opens in the middle of the Ghostex window on your computer, saying who asked and on which computer. It works from the keyboard: it opens with Deny selected and Tab and Shift+Tab move between Deny and Approve; Enter or Space presses Deny when it is selected but never approves, and only Cmd+Enter (Ctrl+Enter on Windows and Linux) or a click on Approve approves. Escape denies a card with a PIN or words to compare (a phone or computer asking to pair or link); on any other card Escape, Close or the corner X put it aside behind an "Approvals waiting" pill in the work area header. A card from a computer you added under Settings > Devices can be approved right where you are. On the phone, open the computer in Devices, then Approvals. When a phone or computer asks to pair with a computer, or another computer asks to link its agents with it (`ghostex computers add`), the phones paired with that computer also get a notification in fixed words that name only that computer ("A device asks to pair with M7-Desktop" or "A computer asks to link with M7-Desktop", then "Waiting for your approval"), never the asking device's own name, PIN or words; a phone pairing over SSH sends none; tapping it opens that computer's Approvals on the phone, where you compare the PIN or words and approve, and the notification itself never approves. A computer that asks to link back waits on its own Approvals, so approve that one on a phone or Ghostex app that owns it. Approve is one click; to require Touch ID or your Mac password (Windows Hello or your Windows password, your password on Linux, Face ID or your fingerprint on the phone) first, set Settings > Permissions > Approve with to Touch ID or password (Windows Hello or password on Windows, Password on Linux; on the phone: "Require Face ID to approve" on the computer's page under Machines); it applies to every device that approves for that computer. A request waits 10 minutes, also across a restart of Ghostex or the computer's gxserver, and an approval is good for that one change only. When the same phone or agent asks again for the same thing, the newer request replaces the waiting one and its card shows instead (check its PIN or words, then approve); a card whose request ran out of time says so ("This request expired. Ask again from the phone.").

Older Ghostex apps and phones keep working with a computer on this version: their Touch ID or Face ID approvals count as a plain Approve. A computer still on an older Ghostex keeps asking for Touch ID or Face ID to approve, as before.

## Secrets (passwords, API keys and 1Password)

When an agent needs a password, an API key or a token from you, it asks in a
private card above the chat box instead of in the chat: the card says what it
needs and why, and has a hidden field with Save privately and Decline. What you
type never shows in the chat, the transcript or the agent's context: Ghostex
writes it to a private file that only that agent's commands can read. The
card's Keep menu sets how long that file is kept: No expiry (the default), 1
week or 1 month. This works for every agent Ghostex runs
(Claude, Codex, OpenCode and the rest), in the chat on the computer and on the
phone, and covers a sudo password too. The card closes on its own when the
agent stops waiting (10 minutes unless it asked for longer). Once you save or
decline, the card goes away on all your devices and one line in the chat says
what happened, such as "Secret saved: SSH password" or "Secret declined: SSH
password"; the line never shows the value. While a
card is open the chat box still works: typing goes to the card until you click
into the chat box, and from then on to the chat. If something you send from the
chat box looks like a key or password, Ghostex warns you inside the box and
sends it only when you press Send again. Agents ask with
`ghostex secret request`; the note every session gets at launch and `ghostex
secret guide` teach them when and how, so tell an agent "ask me for the token
privately" if it asks in the chat instead. You get one card per secret: an
agent asking again for the same thing while its card is open waits on that
card, and within an hour of your answer it gets the same file back without a
new card (also a coordinator's threads, for what the coordinator was given).
If what you typed was wrong, tell the agent to ask again with `--ask-again`.

Settings > Secrets lists the 1Password accounts Ghostex reads from. With
another computer connected, its "Editing settings for" picker shows that
computer's accounts read only (names, accounts and whether each is signed in,
never a value); add, remove and check them in Settings on that computer.

Settings > Secrets lists the 1Password accounts Ghostex reads keys from, adds
one (a name and the 1Password account, such as my.1password.com) and removes
one. It needs the 1Password CLI (`op`, from 1Password or `brew install
1password-cli`) with "Integrate with 1Password CLI" turned on in 1Password's
Developer settings; each account shows whether `op` is signed in to it.
Ghostex keeps only the account name, never a key. Only you add, change or remove an account, here; agents and the CLI are refused. With an account added you
can paste a 1Password reference (`op://vault/item/field`, from an item field's
Copy Secret Reference) instead of a key: in a secret request card, and in the
voice agent's xAI and OpenAI key fields, where the key is then read from
1Password each time it is used. 1Password may ask you to unlock when a key is
read. "Check a 1Password reference", under the 1Password accounts, tries a reference and says only
whether it worked.

Choose ••• > Attach a file or folder > Secret or type /secret in an empty chat box and select Secret.
Enter a public name and a private value. Choose Save privately. The attachment appears
above your draft and below your sent message. The agent gets the name and
file path. Pasting a recognized key fills an open request or offers a new
private file. Paste as text puts it in the ordinary message instead.
The agent's computer keeps the file until you delete it at that path, unless
you pick 1 week or 1 month under Keep. Select the attachment and choose
Copy private file path to locate it. Removing the attachment leaves its file in place.

Only the owner can save a secret or ask Ghostex to read a 1Password reference.
Guests and agents cannot do either.

Settings page: Secrets (`ghostex settings open --tab secrets`). CLI:
`ghostex secret request --label text --reason text`,
`ghostex secret providers list`,
`ghostex secret providers add --name Personal --account my.1password.com`,
`ghostex secret providers remove <id>` and
`ghostex secret providers check --provider <id> --reference op://vault/item/field`
(all three refused from the CLI: do them in Settings > Secrets).

## Notifications and status

Ghostex tells you when an agent needs you: a completion sound when a session
finishes, an attention state on the session card, system notifications
(macOS banners, Windows toasts, and Linux desktop notifications; clicking one on
macOS or Windows opens the session), the tray icon with the number of agents
working (see Tray icon below), and terminal bell detection. On iPhone, paired computers can also send
push notifications through the Expo Push Service while Ghostex is in the
background or closed (see the phone notification settings below); on Android,
push notifications are not available yet, and an ongoing notification lists your
sessions while the app is open.
Claude progress updates do not trigger completion notifications while Claude
reports background work still running. Completion notifications arrive when
Claude finishes after that work completes; requests for your input or permission
still get your attention.
Pi, OMP and Amp sessions ring the same way: a finished turn marks the session
done (for Pi and OMP after any automatic retry or queued follow-up), stopping it
with Esc does not, a provider error shows as a Failed notification, and a
question or confirmation a Pi or OMP extension asks marks the session as waiting
for you.
While an agent has questions in its chat that you have not answered (Ghostex
forms and Live pages with questions, from any turn), the session shows the pink question dot
in the sidebar, the phone's session list and `ghostex sessions` ("answer
requested"), also while the agent keeps working. On the computer, a turn that
asks new questions sends one notification, labelled Needs input with how many it
asked. The dot stays while you look at the session and goes away once every
question is answered (from the form, the page, Voice mode, or typed in the chat as
"Q12: yes"), or the agent withdraws or asks them again.
Voice mode can read these questions to you and answer them by their tag ("answer
Q335 with the first option").
A Ghostex form or page you want to answer another time can be put off
with For later on its card: it stops counting as unanswered (no pink dot, no count
on the chat's ? pill, no notification) but stays answerable, and Back to
unanswered on the card undoes it. Answering it ends For later by itself. To put
one off for a while instead, Snooze it for 1 hour, 1 day, a Custom… time or Indefinite (until you bring it
back): a form
has Snooze beside Skip all (on its card and in its popup), and a page's floating
window has Snooze in its ⋯ menu, which also closes the window. A snoozed form or
page leaves the list of things that need you and the unanswered counts until its
time is up, then comes back by itself; the agent is not told. The choice is kept
by Ghostex, so the computer, the web page and the phone agree.
The ? pill on the chat's working row opens Chat Resources, a list of the chat's
generated content: Ghostex forms, Live pages (with or without questions) and Ghostex visuals,
each row marked by its icon. A small dropdown at the top right, on the header's
line, picks what it shows: All, Pages, Forms or Visuals, with their counts. Items
sit in folding groups (Unanswered, Earlier, and for a coordinator Worker pages):
Unanswered lists waiting questions and For later items oldest first, while Earlier
holds answered forms, pages, visuals, and withdrawn or canceled items newest first,
each with its icon, title, tags and time; click a row to open or jump to it.
On the computer the list opens when you rest the pointer on the pill, and a click
on the pill still steps to the previous unanswered question; on the phone a tap
opens it. The pill says just Resources and stays while the chat has anything to
list, with a number only while a question is unanswered (none: just its word).
The count and the list cover the whole conversation, including what the chat hasn't
loaded. A coordinator's list also has Worker pages: the pages its Workers posted,
closed Workers included, each with the Worker's name. In Coordinator v2, replies
go directly to the thread that asked. In older coordinators, you can review the
page here and reply in the coordinator's chat. When answers are disabled, hover
over, focus or tap the info icon at the top right to see why and where to reply.
Each group (Unanswered, Earlier, Worker pages) shows its newest 30 rows at first
(Unanswered always in full) with its own "Show all N" under them, which loads the
rest; a folded group shows none.
Star a page to find it again: on the computer, Star page in the ⋯ menu at the right end
of its card's window bar, the star on its row in Chat Resources (shown while the
pointer is on the row), or Star page in its window's ⋯ menu; on the phone, Star in
the ⋯ menu of its card or of the open page. A starred page's card and row show a yellow
star and the dropdown gets Starred, which lists only starred pages. Stars belong to
the chat they were set in, are kept by Ghostex across restarts and devices, and are
never shown to the agent. When the agent shows a newer version of the same file,
the star moves to the newest one; unstarring takes it off every version.
Every copy shows a small "Copied!" bubble at the pointer for a moment, whether
it came from a terminal, a chat message, a copy button, or a menu. Copy sound is
off by default. Enable it under Settings > Notifications > Sounds to also hear a
short sound when copying from a terminal, a chat message, the chat composer
(including its right-click Copy menu), a copy button, or a menu (`copySound`).

On the computer, the Notifications bell is off by default; turn it on in Settings > Extensions
(Notifications). It sits in the sidebar's top row, just before the sidebar menu button, and shows how many notifications are unread; the badge turns red while a
permission or approval request waits for your answer. Click it to open the Notifications
panel: one row per session, newest first, saying whether the agent finished a
turn, needs your input or failed, with the last thing it said. A Not sent row stays
until you deal with it, so a session can also show a newer row next to it (for
example Not sent and Failed). Click a row to jump to
that session; the row stays unread until you mark it read (hover it) or close the
panel. Hover a read row to dismiss it. The two buttons at the
top right of the panel are Mark all read and Clear all (hover one for its name);
Clear all also closes the panel. Hotkeys: Cmd+I opens the panel,
Cmd+Shift+U jumps to the latest unread notification, and Cmd+Ctrl+U pushes the
current session to the back of the unread queue and jumps to the next one.
Clearing a session's attention by selecting it in the sidebar, focusing its
terminal, or pressing Escape also marks its notification read, including one
you previously moved to the back of the unread queue. A permission or approval
request stays unread and red in the Notifications panel, with a red dot on its
sidebar row, until it is answered in the agent. Opening or focusing it, reading
its screen, or using Mark all read or Clear all does not remove it while it waits.
For other notifications, marking one read or using Mark all read clears the
finished or needs-input mark on its session in the sidebar.
Scripts and agent hooks can post their own rows with
`ghostex notify --title <text> [--body <text>]`.
A banked Claude or Codex usage reset that is about to expire shows as a red
row; it opens that account's usage dropdown instead of a session.
A Failed row (in the same red; an unread one turns the bell's badge red) means
the agent's run ended on an error Ghostex can tell apart from a finished or
stopped turn: Claude Code, OpenClaude, Empryo, Grok or Kimi reporting a failed
turn, a Pi, OMP, Amp or Mastra run that ended with an error, a Copilot
error it could not recover from, a program reporting a failure, or automatic
retry ending without success. A connection or server error that Ghostex retries
by itself becomes a Failed row only once the quick retries have failed or
retrying ends, and a usage limit, an agent that just exited, and stopping an
agent with Esc or Stop never do. Codex errors that only show on its screen while
Continue automatically is off, ZCode and agents with no failure signal are not
covered, and nothing is sent while Ghostex waits for the network to come back or
for something on the agent's screen to let a retry through.
The bell also covers your remote computers: its count includes unread
notifications from every connected remote computer. With a remote computer in
the sidebar, every row shows its computer's icon right after the title, as a
sidebar row does; clicking a remote row opens that session on its computer, and
reading, dismissing or clearing it updates that computer's own list. Mark all
read and Clear all act on every computer shown. While a remote computer is offline its notifications are hidden and left out of the count, and
the panel says so until it reconnects.

In the phone app, tap the bell in the Sessions header (or its side bar) for
**Notifications**: the same list as the computer's, from every computer the
phone can reach, in two groups, **Unread** and then **Read**, newest first. The
bell's number counts the unread notifications you have not seen yet. Each card
shows the agent, what happened, when, the session's title and the start of the
message. Tap a card to open its session; that does not mark it read. The check
on an unread card marks it read, and on a read card it clears it; an approval
that still waits has no check. The card's ⋯, or a long press, has **Open
Session**, **Mark as Read** or **Mark as Unread**, and **Clear**. Leaving the
list marks the cards it showed as read, except approvals still waiting. The
card of a session that has ended offers **Restore**. The two buttons at the top
right are **Mark all read** and **Clear all**; Clear all also goes back out of
the list. The notifications of a computer that is offline are hidden until it is
back, and a line names that computer. iPhone and Android show the same list. On
Android the ongoing notification lists your sessions that need you first, then
done and failed, then working ones, and tapping a row there opens the session.

The iPhone's **Settings > Notifications** has a master Notifications switch
and, under **What notifies you**, a choice of **Sound**, **Silent** (shown
without a sound) or **Off** for each kind:

- **Approvals** (Sound by default): an agent needs your permission to run a
  command or edit a file.
- **Questions** (Sound by default): an agent asked you a question. **Include
  worker questions** (off by default) also notifies a coordinator's thread's
  question.
- **Waiting** (Sound by default): an agent waits for your reply (not an approval
  or a question).
- **Finished** (Sound by default): a session you talk to finished its turn. A
  coordinator's turn notifies once none of its threads is still working, or
  when it needs you.
- **Errors** (Sound by default): a session stopped on an error, is stuck, or is
  out of usage on every account.
- **Workers** (Off by default): a coordinator's worker finished, stopped moving
  or hit an error. Workers report to their coordinator, so turn this on only to
  hear every report.

A phone app without the three choices has one **Needs you** choice for
approvals, questions and waits. The security notice and a phone or computer
waiting for your approval to pair or link are never Off: they take the sound of
Approvals (of Needs you on a phone app without the three choices), and come
silent when it is Silent or Off; a computer older than 12.11.0 sends no notice
while a phone or computer waits to pair or link with it. A computer whose
Ghostex predates the three choices but has Sound, Silent and Off (11.4.0 or
later) pushes approvals, questions and waits with one choice, the most alerting
of the three, and the never-Off notices take its sound; while the three differ,
the phone's Settings name that computer until it is updated. A computer older
than 11.4.0 knows only on and off: it pushes approvals, questions and waits
while any of the three is Sound or Silent, and every alert it pushes plays the
standard sound, so a kind set to Silent or Off can still sound. Settings do not
name such a computer.

An agent starting or working never notifies, and the session you are looking at
makes no alert or attention sound in the running app; it still shows in the bell
while it needs you. The notices of one session stack together, and several close
together play one sound (a notice within 30 seconds of the last one comes
without it). For quiet hours, use an iOS Focus (iOS Settings > Focus). **Send a
test notification** shows a notice 5 seconds later, so you can leave Ghostex or
lock the phone to see and hear it. Settings from before 11.4.0 keep a kind you
had switched off as Off and take the defaults for the rest. The first answered
iOS permission prompt turns notifications on if allowed and leaves them off if
denied; after a denial, **Open iOS Settings** leads to the system controls.
**Attention notification sound** and **Alert me for** stay under Sound.
An alert names the session, or with **Show session names** off (Settings > Live
Activity) the agent and project, such as **Codex · My project**, with
**Finished**, **Waiting for approval**, **Waiting for you**, **Has a question**, **Ended with an error** or
**Reported to its coordinator** under it, never prompt or reply text. Stopping
an agent yourself does not send an error alert. Alerts and the attention sound
share a limit of one per session every 20 seconds and eight per minute. Without
push, notifications arrive only while iOS lets Ghostex run, not once it pauses
the app; opening the app shows in the bell what needs you, what finished and
what failed, without a burst of old alerts.

A computer that supports push and has accepted this iPhone can also notify
while Ghostex is closed or paused, through the Expo Push Service. iOS decides
when to deliver a push, so it can be late or missing. With Ghostex 11.4.0 on the
computer the same choices apply to pushes: a kind that is Off is not sent, a
Silent one comes without a sound, and Workers notices come only if you chose
them, but a computer without the three choices pushes approvals, questions and
waits with one choice, as described above; a computer older than 11.4.0 sends
Finished, Waiting for you and Ended with an error as before. An unreachable
computer keeps your previous choices until it accepts them on a later
connection, for example when you open Ghostex again. Tap an
alert to open its session; a question goes to its question card when Chat is
available. Notifications on Android are not available yet.

The iPhone's **Settings > Live Activity > Show Live Activity** controls one
card on the Lock Screen and the counts in the Dynamic Island. It starts with
Ghostex open while agents work or wait, lists waiting agents first, then working
agents and briefly those that just finished, with their agent, project, state
and time, not conversation text. **Show session names** on the same page is on
by default, so each row leads with its session's name, as the Sessions list
shows it, and the icon tells which agent it is, so several sessions of one
agent can be told apart; turn it off and the rows lead with the agent's name.
Phones that had it off by default before this change start with it on once;
turn it off again and it stays off. Prompts and replies are never shown, but a session's
name can come from your messages, and anyone who sees your Lock Screen can read
it. Tap a row to open its session; a question
opens at its question card. It ends 15 minutes after Ghostex first notices that
no agent is working or waiting, or when you turn it off; while iOS keeps the app
suspended, it ends the next time Ghostex runs. If a computer needs a newer
Ghostex, the settings page names it and no Live Activity starts until it is
updated. Updates arrive while the app is open, and can also arrive when iOS
wakes it for a push; background updates are not guaranteed. **Keep it updated
while locked** (new in 11.4.0, off by default, under Show Live Activity) lets
one of your computers keep the Live Activity up to date through Ghostex's push
service while the phone is locked, for itself and the computers connected to
it; it needs Ghostex 11.4.0 on that computer, and iOS can still delay or limit
those updates. Off, it updates only while Ghostex is open, as before. Older content says
**Updated** and its time in grey, with the rows dimmed and their times stopped,
rather than claiming to be live.

Add the **Ghostex** Home Screen widget with the iPhone's widget picker: small
shows working and waiting counts and **Needs you** when an agent waits; medium
adds up to three agents; large adds up to eight and the selected computer's
Claude and Codex usage bars when available. StandBy uses the small widget.
The widget shows the app's last saved update, with **Updated** and its time,
not a continuous connection; opening Ghostex refreshes it, and a background
wake for a push can refresh it too. It contains agent, project, state and time,
never prompt or reply text; with **Settings > Live Activity > Show session
names** on, it lists each agent under its session's name instead. Tap the widget
to open Ghostex.

Ghostex combines two sources to know whether a session is working, waiting for
you, or done, and there is no setting for it. Its own detection reads each
agent's hooks, terminal title and screen. Some programs also report their own
status with the Program Status Protocol (OSC 7501): Claude Code 2.1.295 and
newer does, recent Codex betas do, and so can your own scripts. While such a
program runs, Ghostex adds its reports to its detection: failures, what it is
waiting for, its message and progress, and waiting or finished as soon as the
program says so; when the two disagree the more urgent one wins, and running
subagents still keep a session working. With the program's own status, working
shows the orange dot, waiting for permission, an answer or a sign-in shows the blue
dot, finished shows the blue dot until you look, and a failure shows a red dot and
a Failed notification. OMP's tool approvals and questions come from OMP's hooks the
way Claude Code's do, not from its own status: each approval dialog OMP shows and
each question notifies you once, an approval shows the red approval dot until you
answer it, and the session shows working while the approved tool runs. An OMP
session that was already running when Ghostex updated shows them after OMP restarts.
An agent that goes from working back to idle also counts as finished, unless
you stopped it with Escape or the chat's Stop button. Hover the session to read
the program's one-line message (and its progress when it reports one); on the
phone, long-press the session to read it. `ghostex sessions --json --full` shows each session's
reports under `programStatus`, and for a session waiting on you, under `attention`, whether its
turn finished or needs your input, when that turn started working, and which notification it
belongs to once that notification exists.

With Show debug UI controls on, the Program status mismatches log on the
Debugging page records each time detection and a program's report disagree.

Ghostex plays a sound and shows a notification (on the computer and, with push on,
on the phone) only when something needs you. A coordinator's thread (on this computer
or a connected computer) finishing its work never alerts and leaves no Finished row in
Notifications while Workers (`workerNotifications`, Off by default) is Off: it reports
to its coordinator. Any worker question sent to the coordinator's Inbox (Blocked asks, Pings, Live
pages, or a built-in question still waiting after a minute) still alerts you once from the
coordinator even while Workers is Off, and sleeping coordinators keep their pink dot until those
questions are answered. A coordinator that finishes a turn
while any of its threads is still working gets no blue dot and stays quiet; the turn
that ends with no thread working gets the dot and one notification. While threads
work, a coordinator still alerts when it needs you: it asks you something, opens an
ask that holds the work until you answer, or gets a red dot. A red dot always
alerts: an approval only you can grant, a session that is not moving, a session
Ghostex could not restart, and a session that is blocked because every account is
out of usage or it stopped on an API, sign-in or similar error Ghostex couldn't get
past (hover the dot to read why). The exception is a red dot Ghostex is fixing
itself: while Autopilot covers the session, a session that is not moving alerts only
once Autopilot leaves it for you, and an approval it answers (Everything, with
approvals on) never alerts; an automatic switch to an account with room or a quick
retry that gets through never makes the session blocked at all. Other sessions
still alert when they finish, as set by Alert me for, except Ghostex's own background
sessions (the Autopilot supervisor and agent-started `ghostex help ask` helpers), whose
finished turns never alert or leave a Finished row in Notifications on any computer
while waits that need you still notify. The Notifications bell keeps
a row for every other finished non-worker session; one that did not alert is already marked
read.

To hear and see alerts only when you are needed, set Alert me for under Settings >
Notifications to Needs you only (`attentionAlertsFor`, `all` by default). The
sound, the system notification, and phone push notifications from this computer
then come only when an agent asks you something, waits for your permission or
approval, shows a connector card, or ends its message with a 🛑 Blocked or ❓
Needs you section. Finished turns from Ghostex's own background sessions (such as
Autopilot's supervisor) never notify, push or leave a Finished row even under All. You can also
set a separate sound for when an agent needs you under Settings > Notifications >
Agent needs you sound (`needsYouSound`, `same` by default to match Agent finished
sound). Sound volume (`notificationSoundVolume`, 0 to 100, 30 by default), under the
same settings, sets how loud every Ghostex sound plays on your computer, for example
`ghostex settings set notificationSoundVolume 60`; 0 is silent. The phone's sounds
follow the phone's own volume. The Notifications
bell and the sidebar dots still show every finished session. The phone app also has
its own Alert me for under Settings > Notifications, with the same choices, for
its in-app attention sound and local Finished notifications. `ghostex sessions
--json --full` shows `handoverNeedsYou` under `attention` for a finished turn
that ended with Blocked or Needs you.

A session's pane can also get a coloured outline when its agent finishes work or
needs you, until you look at it: turn on Finished-work border under Settings >
Notifications (off by default) and pick its colour from the swatch beside the
switch (`showFinishedWorkBorder`, `finishedWorkBorderColor`).

Phone push notifications pause automatically while you are actively using
Ghostex on this or any connected computer (`quietPhoneWhileActive`, on by
default under Settings > Notifications on computer and phone). Typing, clicking
or focusing Ghostex (the desktop app or the GPUI web build) counts as active,
and connected computers share that activity over their peer link so computer B
stays quiet while you work on computer A. After 2 minutes with no Ghostex
interaction, new events resume pushing to the phone with no backfill for what
happened meanwhile. Approval requests, alerts to check an action was you, and the
Lock Screen Live Activity still go through, and your computer's own desktop notifications and the phone's Inbox
are unchanged. Two computers paired to your phone that are not connected to
each other cannot see each other's activity until they are linked.

Related settings: `completionSound`, `needsYouSound`, `notificationSoundVolume`, `actionCompletionSound`, `copySound`,
`showMacOSAttentionNotifications`, `attentionAlertsFor`, `workerNotifications`,
`quietPhoneWhileActive`, `resetExpirySystemNotifications`,
`showFinishedWorkBorder`, `finishedWorkBorderColor`,
`showNotificationOnTerminalBell` (Settings > Notifications),
`notificationsTitlebarButtonHidden`.

### Tray icon (menu bar, taskbar, Omarchy bar)

While the Ghostex server runs, the Ghostex flower sits in the menu bar on
macOS and in the taskbar's tray on Windows and Linux, even with the app
closed, with the number of agents working right now: beside the flower on
macOS, as a badge on it on Windows and in a Linux tray, and on Omarchy as a
Ghostex widget on the bar with the number as text (it puts itself on the right
of the bar the first time; take it off like any other widget). Click it for its
menu: whether Ghostex is running and how many agents are working or need you,
Open Ghostex, the sessions that need you on any computer (pick one to open it
in Ghostex), then your projects with their working, needs-you and done
sessions. While you are connected to other computers and the app is open, there
is one row per computer instead, with its projects inside (they count in the
number too). Long lists continue in a submenu such as "4 more computers", and
on Omarchy the menu scrolls when it is taller than the screen. Long names end
in "…"; on Omarchy, point at one to read it in full. Below that:
Update to a new version when there is one,
Broadcast mode, Start at login, Restart server (your agents keep running) and Stop server,
which asks first. On macOS it replaces the menu bar item the app showed
before; remove it from the menu bar itself (hold Cmd and drag it off). Windows
may tuck a new tray icon into the hidden icons behind the ^ arrow: to keep the
flower on the taskbar, turn on Ghostex in Settings > Personalization >
Taskbar > Other system tray icons (or drag the flower out of the ^ list). On
Linux the Stop question needs zenity or kdialog; without them Stop server opens
a small submenu to confirm. A Linux computer without a desktop (a server
reached over SSH) shows no icon. `ghostex server restart` does what Restart server
does from a terminal.

### Floating Capture (floating button, screenshots, quick prompts)

Floating Capture puts a small Ghostex button over every app, so you can check
on your agents and send them a prompt without switching to Ghostex. It is a
beta built-in extension, off by default: turn it on in Settings >
Extensions > Staff picks (or Beta) > Floating Capture. While it is off there is no
button, no capture hotkeys and no Floating Capture section in Settings; while
it is on, its settings are under Settings > Integrations > Floating Capture.
Beside the icon, a narrow dark column shows how many
sessions are waiting for you (blue), asking a question (pink) and working
(amber), stacked in that order, across this computer and your remote
machines; only non-zero numbers are shown. Drag the button anywhere; drop it
against the left or right screen edge and it tucks away as a thin tab with the
numbers stacked, sliding out when you hover it. Its spot is remembered per
screen.

Click the button, or press Cmd+Ctrl+Shift+S (Alt+Ctrl+Shift+S on Windows and
Linux), to open its panel: Capture Area (A), Capture App (Space), Capture Screen (F)
and Write Prompt (T), over the
Running Agents list, with Open Ghostex, Hide button,
Restart and Quit. The first three projects in the list start open: click a
project to open or close it (click a session to open it in Ghostex), or type in
the filter above the list to find a project, session or remote machine by name.
Below this computer's projects, each remote machine has its own section with its
projects and running agents; a machine that is not connected shows one row saying
so, with a Connect button. Drag the empty part of the
Running Agents heading to move the panel; it opens there from then on. Use the same
modifiers with A, Space, F or T instead of S to run an action straight away,
from any app. "Hide button" keeps it hidden until you press the S hotkey, or turn
the extension off and on again.

Screenshots hide the Floating Capture windows first. An area capture dims every
screen and starts with a resizable box where your last area capture was; press
Enter or A to capture it, or drag outside it to select another area on any
screen; the current app captures what is on screen inside the window of the app you
were using; full screen takes the screen under the mouse. Every capture opens a
small editor with Crop selected: drag a box to crop and Enter to apply (Enter
with no box moves on to marking up). With the pointer (V), a dot in the middle of
each side of the picture crops it from that side when you drag it. Then add
arrows (A), text (T) and rectangles (R), move and resize them with the pointer,
undo with Cmd+Z, and copy the picture with Cmd+C (Ctrl+C). The toolbar's
icons name their tool and key when you hover them; a text label edits like any
text box, and the background button puts a dark box behind it. Scroll the
mouse wheel or pinch the trackpad to zoom, pan with two fingers or by holding
Space and dragging, and press Cmd+0 (Ctrl+0) to fit the picture again. Drag the empty
part of the editor's toolbar or the prompt box's header to move them, and drag
the editor's edges to resize it; each opens where and at the size you last left
it. Enter adds the picture to the floating
prompt box as `[Image #N]`. Each original and edited picture is saved to
~/Documents/Screenshots on macOS and the Screenshots folder in Pictures on
Windows and Linux.

The prompt box sends to the session you last had active in the Ghostex window
(or the most recently active one), or to any project or running session you
pick from its Send to dropdown, which follows the sidebar's order; your pick
stays for that prompt. It opens where you last left it, or
in the middle of the screen under the mouse, and stays there while you take
screenshots. Add more screenshots with its Area, App and Screen icons or the
hotkeys, and click a picture's thumbnail to edit it again, then press Enter.
The Send to dropdown opens with every project collapsed: click a project to see
its sessions, or type to filter, and Enter picks the first match. A note under the button says where
the prompt went, with Open. The Ghostex window also switches to that session, without
coming in front of the app you are in; turn this off with "Switch to the session
after sending" under Floating Capture in Settings > Integrations. Closing the prompt box without sending keeps the text for next time, and a
prompt aimed at a new session is kept as a draft session in that project,
visible in the sidebar; "Write Prompt"
starts a new prompt, and the small continue button on it brings the draft
back. On macOS, screenshots need Screen Recording
permission for Ghostex. Linux support is X11 only.

Related settings: `ghostexCaptureEnabled`, `ghostexCaptureSwitchToSession`.

## Git and worktrees

In Add Project's path field, paste a folder path, `cd ~/dev/my-app`, a quoted
path, or a path with shell-escaped spaces to browse it; `saved-machine:/path`
selects a saved machine by name or ID. GitHub, GitLab, Bitbucket, Azure DevOps,
and other Git URLs offer Clone a repo. Bare `owner/repo` offers Local folder and
GitHub repository. Clone a repo (its button at the top of Add Project) opens a
panel beside the folders: pick where it comes from (GitHub, picked when the
panel opens, then Git URL, GitLab, Bitbucket, Azure DevOps; a missing GitHub or
GitLab CLI installs from there), type or paste the repository, and it is cloned
into the folder you have open (click folders on the left to choose another; a
folder that is already there is refused). With GitHub picked, the Repository
field lists your repositories from the GitHub CLI (`gh`) on the computer you are
cloning onto: one line each (a lock when private, a fork mark, the time since
the last push), grouped as your own account, then each organisation, then
Shared with you, newest push first. Type to filter, use the arrow keys and
Enter to pick, and Escape to close the list; a typed `owner/repo`, URL or clone
command not in the list still clones as before. The list from the last time
shows at once while a fresh one loads. When that computer's `gh` is signed
out, Sign in runs its `gh auth login` and shows GitHub's one-time code with
Open github.com; the list fills in once you approve. Ghostex stores no GitHub
token. The phone's Add Project has the same list. An older Ghostex on that
computer keeps the plain field. Copied `git clone`, `gh repo clone`, and `glab repo clone` commands
prefill the repository, destination folder name, branch (`-b` or `--branch`),
and supported options (`--single-branch`, `--depth 1`); the panel also has
Branch, Clone branch only and Shallow clone. Repository file links identify the
repository; unambiguous branch links also prefill the branch. Registered paths
offer Open project, and files inside a Git repository offer its root. Clone &
Add closes the dialog and
the clone carries on in the background: a button left of the voice button in
the work area header shows it ("Cloning 14%", the full line on hover), and a
click opens the list of running jobs with each one's progress and Cancel. The
project shows in the sidebar when the clone finishes, with a short "Repository
cloned" message; a clone that fails stays in that list with the reason, Retry
and a close button.

Project headers show the branch and diff stats; the header’s Commit (Git) menu offers
Commit, Push, Create PR (or View PR), Sync with Main (in a worktree), Multicommit &
Release and Release, with persistent running toasts. Commit, Push and Create PR open the Changes view (see
Views) with its commit bar ready, where you review the diff and confirm. Add Worktree in a project's ⋯ menu creates a git
worktree so a second agent works on a branch without touching the main
checkout. Its sessions run in the worktree's folder (Files, Changes, Commit and
the diff counts use the worktree, and several sessions can share one worktree),
and the Project sidebar lists them among the project's own sessions, each with
the worktree's branch on a small line under its title. Right-click such a session for Rename
Worktree and Delete Worktree, or use the project's ⋯ menu, whose Delete
Worktree lists the project's worktrees. To give each worktree its own entry
under its project instead, set Settings > Sessions > Power User Flags >
Worktree sessions to Own project (`worktreeSessionsInProject`; In their repository by
default); the phone follows it, and nothing is lost either way. The Unified
sidebar always lists worktree sessions under their repository. Worktrees can be
renamed and deleted from the sidebar, and merged back with **Merge into main…** in the
Changes view. When a worktree's folder is deleted, the sessions that
worked in it continue in the project's folder with the same conversation, so a
finished session or thread still opens and can be messaged.

A new chat shows a bar on top of its message box that says where it will run, as
one path: **project › computer › where › branch**. Click any part to change it.
The project opens a search over every project on every computer, one row per
project, recent ones first and "No sessions" on a project without one; picking
one moves the draft there, on the computer you last used for that project. The
computer shows while the project is on more than one computer (or the chat is on
another one) and lists the computers that have it; one that isn't connected is
dimmed. Either pick moves the draft: the same agent starts there with what you
typed, and the empty draft closes. In a Git project the where part picks **This
folder** (the project's own checkout, the default), **New worktree** (from a
base branch you pick in the last part, the project's current branch to start
with; that list has a search field and shows the branch picked first, then the
project's default branch),
**Existing** (a worktree the project already has, picked in the last part) or
**Cloud Box** (once Cloud Boxes is set up). With This folder the last part is
the folder's branch, and clicking it switches the folder to another branch
right away: Recent (the branches the folder was on lately), Local and Remote (a
remote branch with no local copy yet, which becomes a local branch tracking
it), with a search; typing a name no branch has offers "Create <name> from
<current branch>". If another chat is working in that folder right then (also
one of another project whose folder is inside the same checkout), the
folder stays put and the line under the bar offers New worktree from that
branch instead. If the folder has uncommitted changes it asks first: Switch and
take them (git carries them along, or says why it can't), New worktree from that
branch, or Cancel. Idle sessions of the project simply find the new branch on
their next turn. With Settings > Chat Box > Branch changed card on (a Power User
Flag, `chatBranchChangedCard`, off by default), when you open a chat whose
folder is now on another branch than the one its last turn ended on (something
else switched it), a "Branch changed" card above the chat box names both, with Switch back to check the old branch out
again (refused while a chat is working in that folder or the folder has
uncommitted changes) and a close button; closed, it stays away until the folder
moves to yet another branch. It does not show for a switch you made from that
chat's own branch pill; it does show when an agent switched the folder. With a worktree picked, sending the first message
creates it (Add Worktree's folder and setup command) and starts the chat there;
the sidebar shows the chat under its project, with the worktree's branch on its row. The
branch is named for you from the message: `spx-123-fix-copy-link` when it names
a ticket, issue or PR (`SPX-123`, `#123`, `owner/repo#123` or their links, using
the title when Ghostex already knows it), else its first words. If the worktree
cannot be made, nothing is sent and the message stays in the box with the
reason and Try again. While the worktree is made the bar lists each step
(create the worktree, the project's setup command when it has one, start the
agent) with its time; the chevron on the running step shows the setup command's
last three lines of output, so a long setup shows it is moving, and a step that
fails shows its output under the reason. Once it works, the new chat starts with
a "Worktree ready from main in 27 s" line; click it to see the steps again.
Each project remembers the last choice.

On a narrow chat the path moves to two lines lined up like a grid (project and
computer over where and branch) and sits in the middle of the bar; a name too
long to fit is cut short, and hovering it (a long press on the phone) shows it
whole. While the message box has focus, **Option+O** opens the project,
**Option+M** the computer, **Option+W** where it runs (then 1 to 4 picks) and
**Option+B** the last part (Alt on Windows and Linux). They take those Option
letters from the message box on a Mac; if your keyboard types a letter with one
of them, change it in Settings > Hotkeys (New Chat: Project, Computer, Where It
Runs, Branch).

**Projects that span several repos.** Ghostex sees a project as spanning
several repos when its folder holds several git repos (a folder of repos), when
it is opened from a `.code-workspace` file whose folders are repos, or when its
repo has submodules. Its header in the sidebar shows a stacked-folders icon and
how many repos it has ("3 repos"). Your home folder is never a folder
of repos: it holds all your other projects, so it shows no Git state unless it
is a git checkout itself. In a new chat with **New worktree** picked,
the bar gets one more part, **2 of 3 repos**: its menu, "Repos in the new
worktree", ticks the repos the worktree session gets, each one from the base
branch you picked or, when a repo has no such branch, from its own default
branch. The project folder's own repo is always in, and a submodule starts from
the commit the repo holding it records. Sending the first message makes one session folder next
to the project folder with a worktree of each ticked repo, all on one branch,
and links to everything else (the repos you left out and plain files), so
paths stay the same; the agent is told which folders are repos. The session's
branch line in the sidebar names them ("add-order-refunds · api, web"). In
Changes the files are grouped under a header per repo with its branch, and the
commit bar says how many repos the commit touches ("Commit 2 repos"): one
Commit makes a commit in each repo with picked files, with the same message (a
submodule commits before the repo that points at it, which then takes the new
pointer). Commit & Push and Commit, Push & PR do the same per repo. If one repo
fails (a hook, a push that is refused), the others still go through, the list
over the commit bar says what each repo did, and the failed repo keeps its files
picked with git's reason and **Try again**. **Merge every repo…** in the commit
bar's menu merges each repo's branch into that repo's own default branch:
repos with no new commits are skipped, and the first conflict stops the merge,
with the toast listing which repos already merged and which were not reached.
**Delete Worktree** opens the usual dialog with a row per repo (its kind and
its uncommitted files); deleting removes every repo's worktree, the links and
the session folder, and never touches the project's own folders. Rename
Worktree renames the branch in every repo and the session folder. The phone
shows the same: the repos part in a new chat's bar, the repo names on the
session's card, and Changes grouped by repo with "Commit 2 repos" (the phone
commits every changed file; picking files and Commit & Push are on the
computer).

Issues Workflow (called Work mode before) ties your sessions to the tickets they
work on. There is no switch: it is on for every project once it is set up. Its
Linear parts (Create Linear Ticket, Linear statuses, Link to Linear issue or
project) appear once a Linear API key applies to the project, and its GitHub parts
(pull requests, GitHub issues and GitHub Projects) once `gh` is signed in on this
computer (`gh auth login`). It does not need Workspaces. A session is linked to
its GitHub pull request, its GitHub or Linear issues and a Linear project; its
card shows them the way every session's links show (the **Session links in the
sidebar** setting, below), and the Issues view (see Views) shows a ticket's
details. Links come from the session's branch on their own (a branch named like
`yahia/spx-1245-copy-link` or `yahia/218-arabic-plan-cards`), from the PR Linear
attached to the issue, or by hand: right-click the session, choose Link to, then
Pull request…, Linear issue…, Linear project… or GitHub issue…, and pick from the
list (the session's own repo comes first; type to search, Enter links it). A
session can link several Linear issues shipped in one PR; tick them in the list.
Something already linked shows its ID in the menu, Unlink removes it, and Back to
automatic lets the branch decide again. Each workspace picks one **Primary
tracker** in Settings > Workspaces: Linear, GitHub or Jira
(`ghostex issues tracker linear|github|jira`; a workspace that never
picked uses Linear when it has a Linear key, otherwise GitHub, and a team's
owners pick Linear or GitHub for the whole team). Jira works with Jira Cloud
(`<name>.atlassian.net`): in Settings > Workspaces, the **Jira** row takes the
site, your Atlassian email and an API token (make one at id.atlassian.com >
Security > API tokens) and checks them with Jira before saving; from a
terminal outside Ghostex, `ghostex issues jira --site acme.atlassian.net --email you@acme.com`
asks for the token without showing it (or reads it from standard input), and
`--clear` signs out. The token is kept only on this computer and sent only to
that site, and only you can set or remove it: agents, and commands run in a
Ghostex session or terminal pane, are refused. With Jira, a branch
named like `acm-12-fix-login` links issue ACM-12 (any project key the sign-in
can see), the Issues view lists your open issues, `ghostex link-session
<session> --jira ACM-12` links one by hand, and Create ticket opens Jira's own
Create page. With GitHub, Link to offers GitHub issue…
and GitHub project… instead of the Linear ones, and the card shows the GitHub
Project the issue or PR is on (with its Status) instead of a Linear project;
`ghostex link-session <session> --github-project <owner>/<number>` (or `none`)
sets it by hand. Reading GitHub Projects needs one more `gh` permission: run
`gh auth refresh -s read:project` (Settings > Workspaces shows it while it is
missing). From a terminal, `ghostex link-session
<session> --pr 6538 --linear SPX-1245 --issue 218` does the same and `--auto`
goes back to what the branch says; `--candidates linearIssue --query text` (or
`pullRequest`, `linearProject`, `githubIssue`, `githubProject`) lists what the Link
to list would suggest. The phone's session menu has the same Link to, with the
same rows. When a linked PR is merged, its card offers
Clean up (remove the session's worktree and park the session; a worktree with
uncommitted changes is kept) or Keep, once per PR; `ghostex issues cleanup
<session> clean-up|keep` answers it from a terminal. Until you answer, the card's
PR badge shows a merge icon and the PR number: click it (tap it on the phone) for
Clean up and Keep, or right-click the session (long-press on the phone) for Clean
Up Worktree and Keep Worktree.
With **Show links on coordinator sessions** on, a coordinator's merged threads appear instead in a collapsible "Merged worktrees"
section in the coordinator's Links pop-out (hover the coordinator in the sidebar; open
its Links sheet on the phone), with Clean up and Keep in the section header to answer
them all at once (`ghostex issues cleanup-threads <coordinator> clean-up|keep`), plus
per-worktree Clean up and Keep buttons on each row. With **Auto clean worktrees** on
(Settings > Extensions > Storage, off by default), Ghostex removes a merged
thread's worktree and puts the thread to sleep on its own, but only for a thread its
coordinator started (never one it adopted, and never a coordinator or your own session),
quiet for at least 20 minutes, not open on screen, with no message from its coordinator
still on its way, on its branch's own merged PR, and with nothing a removal would lose:
no uncommitted changes, no files git ignores outside build folders (such as `.env`), no
changes git status hides, and no commits outside the merged PR. Build and cache folders
(`node_modules`, `target`, `dist`, `build`, `.next`, `.venv`, `__pycache__`, `.turbo`,
`.pytest_cache`, `coverage`, `.cache`) and `.DS_Store` and `*.tsbuildinfo` files count as
rebuildable and may go, so a local database kept inside `build/`, `dist/` or `target/` is
removed with them; keep it elsewhere in the worktree to have the worktree kept. It keeps the branch.
The same switch also covers every other worktree Ghostex made: merged ones with nothing
uncommitted or unpushed, and unmerged ones unused for 30 days (or the 14, 60 or 90 you
pick), whose unsaved work is first saved to a hidden git commit.
Clean up keeps such worktrees too and says why ("Kept: <why>" on each kept worktree's
row). A cleaned-up thread stays where it was: waking it or messaging it is
refused (a message to it too, with what to do), never moved onto your own
checkout; Undo in the Merged worktrees section puts the worktree back on its branch and the thread
can run again, whether Ghostex cleaned it up or you did. After cleanup, the section
shows "Cleaned up N worktrees" with Undo (`ghostex issues cleanup-threads <coordinator>
undo`, or `dismiss` to hide the line); anything it could not clean up stays listed in
the section. Finished threads (PR merged, nothing running or waiting) fold behind the
coordinator's "N finished threads" row however recently they ran. Turn **Offer Clean
up when a PR merges** off in Settings > Sessions > Session Cards to never get it, which also
stops the cleanup on its own (on by default). With **Title sessions by their branch** on (same page, in its Power User Flags, off
by default), a session on a branch other than main is titled by that branch,
without your name and the ticket ID, until you rename it. Linear status needs a
Linear API key: set one per workspace in Settings > Workspaces, or for one
project in Settings > Projects: pick it in the **Project** dropdown, then set
**Issues Workflow > Linear API key** (the line under it says
whether the project uses its own key, its workspace's or the shared one, and
Remove goes back to the workspace's). Or run `ghostex issues linear-key`
in a terminal outside Ghostex and paste it (it is not shown; that sets the
Personal workspace's key, which a workspace without
its own uses; `--project-id <id>` sets one for a single project, `--clear`
removes it). Only you can set or remove a Linear key: agents, and commands run
in a Ghostex session or terminal pane, are refused. GitHub status comes from `gh`, so sign in
with `gh auth login`. `ghostex issues status` says what is set up.
`ghostex work-mode …`, the old name, still works for every one of these commands.

Every session, in any project, keeps a list of the pull requests, GitHub issues
and Linear tickets it is linked to, and gathers them by itself: the PR of the
branch it is on (and of branches it worked on before, when it has a worktree of
its own), the issue or Linear ticket its branch names, the PRs and issues the
agent opened (`gh pr create`, `gh issue create`), the issues a linked PR closes,
and the Linear tickets you name in the chat yourself (with a Linear API key set;
only IDs of the Linear teams that key sees count). Only your own messages link a
ticket: one only the session's agent named in its reply is offered under Suggested
instead, to link with one click. A ticket ID or link in another agent's message, a
thread report or a coordinator's brief, in a tool's output, a file the agent read,
a quoted (`>`) line or a fenced block counts for nothing, neither link nor
suggestion. A ticket linked that way before 2026-10-27 left the list unless you
pinned it (or comes back under Suggested when the agent's own reply named it). An
agent adds one it works on with `ghostex link add <url|#123|ABC-123>` from its own
terminal. A coordinator links (and unlinks) its threads on another computer the same
way, `ghostex link add <url> --session <thread's ref>`, but only threads it started there
itself; no other session can change links on another computer. A PR or issue link of the
project's own repos that you or the session's
agent only wrote in the chat is offered under Suggested too. A coordinator's own
replies suggest nothing (they mostly repeat its threads' reports); there only the PR
and issue links you write yourself are suggested. Suggested shows the five
newest; when there are more, Show all under them lists the rest, and Show fewer folds
them again. A suggestion's × (click it twice, like a linked link's) dismisses it for
good: it moves under Removed, where Restore puts it back under Suggested, and a Linear
ticket you later type yourself still links. The × on the Suggested header removes
every suggestion the same way (the first click turns it red with Remove all?, the
second removes them; on the phone, tap it twice). The + in the list's header (Add on the
phone) links one by hand: type `SPX-123`, `#123`, `owner/repo#123` or `!123`, or paste a
GitHub, GitLab merge request or Linear link, and press Enter; Ghostex asks GitHub whether a bare number is
a PR or an issue, and says so under the field when it can't read it or GitHub doesn't
know it. The strip of pills along the top of the chat box ends with a Links pill
that reads like the sidebar's badge, in the softer colours of the project header's
+/- line counts: a link icon and one link's number or ID, with a + after it when
there are more (`#123`, `SPX-123+`); with no links yet but suggestions it says
`3 suggested`, muted and dashed. Click it for the whole list, which opens above the
chat box, lined up with the pill like the other pills' menus:
each link with its icon (a branch for a pull request, the
GitHub mark for an issue, the Linear logo for a Linear ticket, coloured by its
state; rest the pointer on the icon to see the state in words, with a pull request's
checks and review), number and title, and under it, only when there is something to act
on, an open pull request's checks (passing, failing or running) and review (review
requested, approved or changes requested) or the pull request that closes an issue.
Suggested and Removed links look the same, with a link button (Link) or a restore
button (Restore) where a linked one has its ×. The list
leads with Open, the links that still need something, then Merged / Closed
(folded until you open it), Suggested and Removed, each listing pull requests,
then issues, then Linear tickets. Each group folds with the
chevron on its header and keeps its count; what you fold stays folded in every
session and after a restart (the phone keeps its own). Click a link to open it; **Open
session links in** (Settings > Browser) opens them in the internal
browser (the default) or your default browser. In the internal browser a link opens in
its session's project, switching to that project when another one is on screen. Click
a link's × and then Remove?
within three seconds to remove it; a removed link never comes back by itself. Click
the pin beside the × to pin a link (the main issue or PR of the session, say): pinned
links lead a Pinned group at the top of the list, pinned issues and Linear tickets
first, then pinned pull requests, and the
sidebar always shows them under every Session links choice but Off (with Badge, the
badge names the pinned link). Click the pin again to unpin.
`ghostex link pin <link>` and `ghostex link unpin <link>` do the same. **Watch this PR**
in a pull request's ⋯ menu (on the phone, touch and hold it) has Ghostex message the
session's agent when the pull request changes: checks fail or pass, someone reviews,
comments or asks for changes, it is approved, its branch starts to conflict, it goes from
Draft to Ready, someone is asked to review it or it is assigned (it says so when that is
the account `gh` or `glab` is signed in as), there are new commits on a branch the session
is not on, or it is merged or closed. A watched pull request shows a small eye after its
number, on the Links pill and on the sidebar's badge; its row says Watching and when it last
told the agent, or why checking it fails (such as `glab` not signed in). When the same pull
request is linked to several sessions, the ones that don't watch it say Watched in and the
name of the session that does. Watch is off until you turn it on, unless **Watch pull
requests automatically** (Settings > Browser > Links) picks one session per open pull
request: the one whose agent opened it, else one on its branch, else one that linked it to
review it; Its coordinator hands a coordinator's thread's watch to its coordinator. A pull
request you switched Watch off for is never watched again by itself.
`ghostex link watch <link>` and `ghostex link unwatch <link>` do the same. The pin and the
× show when the pointer is on a link (a pinned link always shows its filled pin). Each
link keeps what was last read about it, so its title and state show right away after
Ghostex restarts; a link not read yet says Loading… until its state is known. A Linear
ticket Linear no longer has (deleted, or not visible to your key) shows grey as Not
found under Merged / Closed.
A removed link leaves its group at once and stays under a Removed group, folded until you open it, at the bottom of the list
(on the phone's sheet too) with Restore, which puts it back as it was and lets it
join by itself again. In the sidebar, **Session links in the sidebar**
(Settings > Sidebar, in its Power User Flags) picks how a card shows them: Always (a line of chips
under every card that has links), Selected session (that line only under the
session you have open), Badge (the default: a small badge on the card with one link's
number or ID, the pinned one, else the only one, else the most pressing, with a + after it
when there are more, such as `SPX-123+`, coloured by the most pressing link in the soft tones of the project
header's +/- line counts: green for open work, red for failing checks or changes asked for, amber for a
review asked for or checks still running, purple once merged or closed), Open work only (a line of the ones
still open, none once they are all merged or closed), or Off. A session with no
links yet but links the chat mentioned shows a muted, dashed badge counting those
suggestions on a line under its name, with every choice but Off. Rest the pointer on a
card that has links and, after the tooltip delay, a card opens beside the sidebar
listing them the same way, with the same open, ×, Remove? and Link as the
header's list. It is as tall as what it shows and grows or shrinks when you fold a
group; past half the window's height the list scrolls inside it. It stays while the pointer is on the card or its row (Off shows no
card). A red dot on +N means a link behind it has failing checks; Ghostex sends no
notifications for link changes. A GitLab merge request (gitlab.com or your own
GitLab) links the same way, through the GitLab CLI (`glab`, signed in to that
GitLab): `ghostex link add <its URL>`, `!123` in a GitLab project (or
`group/project!123`), or `ghostex link-session --pr <URL|123>`. It shows as a pull request
named `!123`, with its pipeline as the checks, its approval as the review and
whether it conflicts, and the branch's own merge request joins by itself. Merge,
Ready for review, Close, Fix (the failing jobs and the end of their logs), Resolve
and Watch work on it as on a GitHub pull request (`ghostex link watch|merge|ready|close
<link>`, `ghostex link task fix|resolve <link>`); a watched merge request also tells
the agent about new commits on its branch when the session is not on that branch
(reviewing someone else's merge request). GitLab issues can't be linked. Sessions on a connected remote machine show their links the
same way, and pinning, removing and restoring act on that machine. On the phone, the chat's bar above the composer
has the same Links pill: tap it for the whole list (touch and hold a link for Copy link, Pin or Unpin and Remove, which asks
Remove? first; Link adds a suggestion). The
phone's session list follows the computer's Session links in the sidebar, and a
session's long-press menu has a Links row that opens the same list.

Coordinators hide their badges, Links list, chat pill and Link to menu by default.
To show them on the computer and phone, choose Advanced in Settings > Experience
and turn on **Settings > Sidebar > Power User Flags > Show links on coordinator sessions**
(`ghostex settings set showCoordinatorLinks true`). Hiding them keeps the links
and PR watches intact. Worker threads and other sessions keep their own links.

Open links
are checked again every few minutes while their session is in use and every half hour
once it has been idle for a day; opening a session's links list (or running
`ghostex link refresh`) checks its links at once. Merged or closed ones stop being
checked.
`ghostex link list [--session <session>]` prints a session's links and
`ghostex link remove <link>` removes one and `ghostex link restore <link>` brings it back. Settings: `sessionLinkOpenTarget`
(`embedded` or `external`), `sidebarSessionLinks` (`always`, `selected`, `badge`,
`open` or `off`), `autoWatchPullRequests` (`off`, `session` or `coordinator`).

To start a piece of work from a new ticket, open the project's "…" menu and choose
More > Create Linear Ticket… (it shows once a Linear key applies to the project; in a
workspace whose primary tracker is GitHub it is Create GitHub Issue…, once `gh` is
signed in,
which makes the issue in the project's repo and works on
`<your GitHub name>/<number>-<title>`), or click **New ticket** at the top of the
Issues view, which opens the same
dialog for the repo the list is filtered to and otherwise lets you pick the
project. Give it a title and, if you like, a description, a team and a Linear
project; it is assigned to you unless you turn that off. With Start work now on,
Ghostex creates the ticket and starts the agent you pick in a new worktree on the
branch Linear suggests for it, linked to the ticket. Nothing is sent to the agent:
you type the first message. To start on a ticket that already exists, run
`ghostex issues start SPX-1245` (or `#218` for a GitHub issue, which works on
`<your GitHub name>/218-<title>`, or a PR link or `--pr 412` for a pull request,
which works on the PR's own branch and links the session to the PR and the issues
it closes); a second session on the same ticket joins the first one's worktree and
branch. Add `--cloud` to start a Claude Code cloud session on the ticket's branch
instead (with the task from `--prompt-file`, or the one Ghostex writes from the
ticket); it prints the session's link. `ghostex issues create-ticket --title "…"
--start` does both from a terminal (a GitHub issue in a GitHub workspace). New session still
starts on main with no worktree.

A Work workspace can share a team backend (part of Workspaces, so turn that on
in Settings > Extensions first): your team's own Convex project (not
one Ghostex runs), which receives Slack and Linear events while your computer is
off and hands requests to the right person's Ghostex as soon as it is online. One
person sets it up with `ghostex team deploy --workspace <name>`, which uses their
Convex CLI login (`npx convex login`) to create the project, deploy Ghostex's
functions and make them the team's owner; it prints the Slack and Linear webhook
URLs, and the Slack signing secret and Linear webhook secret go into the Convex
project's environment variables (`SLACK_SIGNING_SECRET`, `LINEAR_WEBHOOK_SECRET`).
Its last step connects this workspace to the new project. Settings > Workspaces makes a one-time
invite link (valid for a week), and each teammate joins with it there; joining,
invites, the team's Linear keys and its Slack flow are in Settings > Workspaces. So that a Slack request reaches you, link
your Slack user once: send @Ghostex any message in Slack, and its private reply
gives the exact command, `ghostex team identity --slack-user U012ABC --slack-code
gxl_…`, with a one-time code that works for 30 minutes (Ghostex needs it to know
the Slack user is really you).
`ghostex team status` shows the connection, `ghostex team ping` checks that your
Ghostex receives requests, and `ghostex team leave` disconnects. The same is in
Settings > Workspaces under each Work workspace: **Team (Convex)** joins with a
pasted invite link, shows who you are in the team, and has **Copy invite link**
(owners) and **Leave**; **Your Slack user** links your Slack member ID with the
code from that private reply; and **Set
up a new team** shows the `ghostex team deploy` command to run in a terminal,
because deploying needs your Convex CLI login.

With the team backend in place, anyone can start work from Slack. In a thread,
type `@Ghostex cloud <what to do>` or `@Ghostex local <what to do>` (`/ghostex
cloud|local …` works at the top of a channel, where there is no thread to read).
Ghostex reads the whole thread, finds the Linear ticket (or GitHub issue or PR)
it mentions, asks which one when there are several, and creates a Linear ticket
from the thread when there is none, in the Linear project (release) the thread
links or the channel is mapped to. In a team whose primary tracker is GitHub it
looks only for GitHub issue and PR links, and when there is none your Ghostex
creates a GitHub issue in the channel's repo with `gh` (assigned to you) before
it starts. A thread that names only a PR works on that
PR's branch. Each ticket gets one working thread in the team's working channel,
tagging only you and the dev/QC owner, whose first post lists the requirements
your Ghostex summarised from the thread with a quick Claude call; and one working
session: a later request for the same ticket goes to that session instead of
starting another. `cloud` (the default) starts Claude Code on the web for the
channel's repo; `local` starts a session on your computer in a worktree on the
ticket's branch. A later request for a cloud session's ticket is sent to that
cloud session from the Ghostex that started it; a cloud session cannot post
milestones to Slack, so its working thread shows its link instead. If your Ghostex
is off, the request waits and starts when it is back. The thread you asked in gets
the working thread's link once and, at the end, only the final result (every
ticket's, when you asked for several). In a watch-only channel Ghostex only reacts 👀 and
forwards the request to the ticket's working thread. Sessions started from Slack
post milestones with `ghostex slack post --session <session> "<text>"` (`--final`
for the result). Setup: create the Slack app from `ghostex team slack-manifest`
(an app made from an older manifest needs the `channels:read` and `groups:read`
scopes added and the app reinstalled before the Issues view can show channel names),
store its token and signing secret with `ghostex team slack-connect` (read from
stdin, on the computer that deployed the team), then set the flow in Settings >
Workspaces: the **Slack** row's **Copy app manifest**, whether the bot token and
signing secret are stored (with the `slack-connect` command to copy), and the
workspace's **Team flow** section for the working channel, watch-only channels,
repos for new work (and a Linear project for the tickets each channel's work
creates), where new work runs, the default Linear team and the team instructions.
Only you change the flow there; `ghostex team flow show` reads it, and agents and
the CLI can't change it. The team instructions are added to every session started
from Slack. **Never work without a ticket** is
always on. Only the team's owners can change the team flow; members see it
read-only.

Slack commands find and create Linear tickets with the team's Linear key. Only the
team's owners set it: paste it in **Linear for the team** under the Work workspace
in Settings > Workspaces (members see whether it is set and who set it); agents and
the CLI can't set it. Tickets created
with it show the key's owner as their creator in Linear. To be the creator of the
tickets you request from Slack yourself, turn on **Create my Slack tickets with my
own Linear key** there: Ghostex stores the
workspace's own Linear key (its **Linear API key** row) in the team's Convex project
for you, keeps it up to date when you change that key, and removes it when you turn
the switch off or leave the team; everything else still uses the team's key. The
team's Convex admins can technically read stored keys. Ghostex also fills in your
Linear user from your workspace's Linear key, so tickets created from your Slack
requests are assigned to you.

New worktrees (from New worktree, Add Worktree and coordinator threads) are made
beside the project, as `<project>-<name>`. To keep them somewhere else, for example
on a second disk, set Settings > Projects > Global settings > Global Defaults >
Worktrees folder (`globalWorktreesFolder`, or `ghostex settings set
globalWorktreesFolder /data/worktrees`): new worktrees then go into a subfolder per
project there. Worktrees you already have stay where they are.

Related settings: Settings > Projects > Global settings (a fold at the top of the
page, closed by default with a summary of what is set) > Global Defaults (worktree
command, worktrees folder, docs directory), Settings > Projects > Issues Workflow > Linear API key (for
the project picked in the page's Project dropdown), `hideProjectHeaderDiffStats`,
`showProjectEditorDiffFileCount`,
`showUntrackedProjectDiffWhenNoTrackedChanges`. Issues Workflow:
`titleSessionsByBranch`, `offerCleanupWhenPrMerges`, `ghostex issues
status|linear-key|tracker|create-ticket|start|cleanup` (old name `ghostex
work-mode`),
`ghostex link-session`. Team
backend: `ghostex team deploy|identity|status|ping|leave`. Slack:
`ghostex team flow show|slack-manifest|slack-connect`,
`ghostex slack post`.

## Extensions, Open In, and integrations

- The **Extensions** group on the Settings icon rail, just above About at the
  bottom, lists the Extensions page first and then the add-on pages: Workspaces,
  Cloud Boxes, Connectors, Actions, Open In, Beads, Storage, Grok Bot Embed,
  Freefall, Default Apps and Debugging, each only while it is shown. Debugging is a built-in extension, on
  by default, with its switch in the Extensions page's Built-in tab; Connectors
  and Default Apps are in beta, off by default, with switches in its
  Staff picks and Beta tabs (`connectorsHidden`, `osIntegrationHidden`,
  `debuggingHidden`). **Experience > Advanced** never hides a page: it only shows
  or hides the Power User Flags inside pages. A search lists only the pages that
  match.
- Settings > Extensions is in tabs: **On** (everything that is on, from every
  other tab, grouped under the tab it belongs to with how many are on there;
  something limited to some projects or Spaces says so on its row, and
  something you turn off there stays listed, switched off, until you leave the
  tab, so a slip is one click to undo), **Built-in** (parts of Ghostex you can
  switch off), **Views** (project websites, code and files, planning, the view
  order with Arrange views, and your own views), **Panels & menus** (header
  buttons and ⋯ menu entries), **Installed** (extensions you installed, Install
  from folder…, and Collab), **Community** (the audited third-party extensions
  you can install; a new one carries a New pill) and **Beta**. Staff
  picks, the first tab, opens with **From the Community**: the Community
  extensions we feature, such as Mobile Emulators (Beta), which mirrors and drives
  Android phones, Android emulators and iOS Simulators beside your agents. Then come the built-in
  features we'd turn on first, grouped by what they're for: Work on code, Talk to your agents, Keep
  track of your sessions, Bots and automation, AI sites inside Ghostex and Your team's tools. Each
  card is the same switch as on its own tab (it stays listed there too), and a Beta feature carries
  a Beta pill. Each tab shows its count, and Settings
  reopens on the tab you had open. Every extension is a card of its own row:
  every card the same height, with its icon, its name and one line of what it
  does, cut short with "…" when it is longer (point at that line, or at the (i)
  that appears beside the name, to read all of it); a card that is off shows
  its name and icon greyed out. The search box at the top of
  Settings searches every tab at once: while you type, the page lists the matches
  of every tab and each tab shows how many it has. Each tile's switch turns it on
  or off, and its actions (Edit, Remove, Reinstall) appear when you hover it.
  Clicking an installed or Community extension's tile (anywhere but its switch,
  buttons and (i)) opens its page: what it does, its settings, permissions and
  version, with Update, Uninstall or Install; the arrow at the top goes back to
  the same tab. Extension commands use the active local project's folder unless the
  extension supplies a folder; relative folders are resolved inside the active
  project. Installing or updating a third-party extension first lists what it
  asks for (permissions, a background process, a remote website) and grants only
  that; an update always shows the list again, and permissions you removed stay
  removed when it updates. When an install or update can't download the
  extension, a card says why (no connection or a proxy setting such as
  `NO_PROXY`, a firewall or proxy blocking it, a server error, or a file that
  didn't match its fingerprint), with Try again and the raw error behind
  Details.
  Beta holds features that are still early, each off until you turn it
  on, and every one of them except Terminal shaders is on Staff picks too, with a Beta pill: GBots, Workspaces (it brings workspaces and the team's Slack flow),
  Read aloud, Connectors, Default Apps, Floating Capture, Background
  compaction, All Automations, Low memory and disk warnings, Terminal shaders
  (macOS) and Tool call lines. They replace
  the single Enable Experimental Features switch; anyone who had it on keeps
  each of these as it was.
  Built-in holds whole parts of Ghostex you can switch off to keep the app
  simple: Actions (off by default), Open In (on by default), Cloud Boxes (off by
  default), Delayed Send (off by default), Close After Done (off by default) and
  more, such as Voice agent, Session notes and Catch Me Up. Spaces has its own
  switch in Settings > Sidebar. Turning one off removes it everywhere at once (its header button,
  Settings pages and rows, hotkeys, Quick Access rows and menus) and turning it
  back on restores everything you had set up. Settings: `actionsHidden`,
  `openInTitlebarButtonHidden`, `cloudBoxesEnabled`, `delayedSendEnabled`,
  `closeAfterDoneEnabled`; Spaces: `sidebarSpacesEnabled`; Beta:
  `gbotsEnabled`, `workspacesHidden`, `readAloudHidden`, `connectorsHidden`,
  `osIntegrationHidden`, `ghostexCaptureEnabled`, `backgroundCompactionEnabled`,
  `allAutomationsEnabled`, `computerLoadWarningsEnabled`,
  `terminalShadersEnabled`, `chatToolCallLines`.
  **Sidebar extensions** (such as Workbench) put their own content in the
  sidebar, drawn by Ghostex with its own rows and menus. One can add a button to
  the sidebar's top row that shows its panel instead of your projects (press it
  again, or open a project from the panel, to go back; opening a session from it
  keeps the panel on screen), sections above or below your projects (a Today
  list, for example), and a view in the side panel's view list. To keep an
  extension's panel next to your projects, right-click its button at the top and
  choose Show Below Projects: the sidebar splits, with Projects above and the
  panel below, each scrolling on its own. Drag the line between them to resize,
  click the panel's title to fold it to one row (dragging it nearly shut folds it
  too), and right-click the title and choose Move Back to the Top to undo it. With
  more than one extension down there, the title has a button for each to switch
  between them. The size and fold are kept between launches. The open session is
  highlighted in an extension's list. In an editable list, click an item's circle to tick it, use Add
  item, and right-click an item to rename or delete it; the extension sees your
  changes. A project or session in a panel shows its live status and opens on a
  click. If you allow **Send to a coordinator on click** when installing an extension,
  **Send review** sends the exact message shown to the listed project's main
  coordinator. The panel stays open and your draft stays untouched. With only
  **Open projects and sessions** allowed, **Open draft** adds the message to the
  chat box for you to send. A panel can also hold a small web page of the extension's own (a chart,
  for example, like Workbench's This week under Focus); it loads when it comes
  on screen and closes after your Project Auto Sleep time once it is out of
  sight. What a panel may do is limited to what you allowed when you installed
  it: See your projects, See your sessions, Open projects and sessions, Start
  agents, Hear from your agents (an agent can tell it about its own thread
  only), Message a thread when you tap its panel (one short message, right
  after your tap) and Tell new agent sessions about it (one short line added to
  what agent sessions are told when they start or resume, except coordinators
  and their threads; it stops once the extension is off or uninstalled). A
  panel's section can fold under its heading, a long list shows its first items
  with "N more", and a text can be editable: click it to rewrite it in place.
  The **Work items** extension (it was Thread brief) uses these: while it is on,
  every ordinary session keeps its own work items the way a coordinator does,
  in the same Work panel (the **Work** button in the window's header, with its
  Topic), with what it asks you as rows above the chat box and on the phone.
  It adds nothing to the sidebar. New and resumed
  agent sessions are told about it and its **work-items** skill is in place only
  while it is on; turned off, ordinary sessions work exactly as before and
  `ghostex work item` refuses in them. Coordinators keep theirs as before, and
  their threads keep none. Updating from Thread brief turns each session's
  brief into its work items once (the objective becomes the Topic).
  A sidebar extension's button or sections are turned off on its page in Settings >
  Extensions (Sidebar mode, Sections in Projects). On the phone, the extension's
  button sits in the sessions list's header, its sections show in the Project
  list, a tap ticks an item or opens it, and a long press opens its options
  (rename, delete, the project's or session's menu), and a web page shows as
  Open on computer; side panel views stay on the computer. Agents and scripts can read a
  panel with `ghostex extensions panel get <id>`; only the extension itself
  changes it. Settings: `sidebarModeHidden`, `sidebarSectionsHidden` (extension
  state); CLI: `ghostex extensions panel get|set|patch|events`, and inside an
  agent's session `ghostex extensions message <id> <name>`.
  **Chat extensions** (such as Prompt Enhancer and Follow-ups) add to the chat
  box: actions in its Extensions pill (Enhance prompt, for example, which
  rewrites your draft; some have a shortcut, and some show only while the draft
  has text) and small strips above the chat box (follow-up suggestions after a
  reply, for example; click one to put it in the chat box). They run inside
  Ghostex on your computer and get only what you allowed when you installed
  them: Read your draft, Change your draft, Ask your Background model (it uses
  the model set in Settings > Background model and says so when that is Off), and Read
  your chats (a chat's title and its last reply). When one tries something it isn't
  allowed to, the message says what was refused and which permission it needs. One whose code keeps failing
  is switched off, and its page in Settings > Extensions says why; turn it back
  on there. The phone shows the same actions and strips. Extension authors run
  a folder in place with `ghostex extensions dev <folder>` from their own
  terminal (it shows as Dev and reloads when they save; a change that fails to
  load keeps the last good version; `--stop <id>` ends it) and read its console
  with `ghostex extensions logs <id> [--follow]`.
  The Edit (pencil) button on a tile chooses where that view, header button, or
  extension appears. Pick **Everywhere** or **Only in selected places**, then
  choose projects and spaces from the dropdown next to **Except in** (or
  **Show in**), so a view can be hidden in one project without listing every
  other one. Once a space is picked, **But keep in** (or **But not in**) lists
  projects that should ignore their space's choice, because a project's own
  setting wins over its space, and a space wins over the default. A sentence
  under the choices spells out the result. Worktrees follow their parent
  project, and a project inside a group follows the group. A card narrowed this
  way shows its scope under its description, and the view or button is simply
  absent wherever it is hidden, so its hotkeys and command palette entries go
  away with it. Custom views under Your views keep their own Available in
  picker inside their own editor.
  To delete one of your own views, open it with its pencil button and press
  **Delete** at the bottom of its editor (or hover its card and click the
  trash button), then confirm. The view is removed from every project and its
  tab closes. Built-in views and the built-in templates cannot be deleted, only
  switched off; a template you saved yourself has its own remove button in the
  Add view template list.
  Star saved Claude and Codex accounts in Settings > Accounts (the Related
  settings links at the bottom of this page open it) to show their usage at the
  bottom of the desktop sidebar, or unstar them to hide it. The meters are the
  last thing in the sidebar, with nothing under them, four per row. To hide
  them, point at the meters and click the small button that shows above them,
  at the right (its tooltip is Hide account usage), or right-click a meter and
  choose Hide account usage. While they are hidden nothing is drawn at the
  bottom. Move the pointer to the bottom of the sidebar and the usage icon, a
  small chart, shows at the bottom right: point at it and every starred account
  floats over the bottom of the list, without moving the list; the icon turns
  into a pin, and a click on it keeps the meters there. Ghostex remembers
  whether they are pinned. The icon is only there once you have starred an
  account and hidden the meters. Both the button and the icon can be reached
  with Tab.
  Codex and Claude meters show 5h usage above weekly usage when both apply.
  Claude plans without a 5h limit show Fable usage above weekly usage.
  A circular arrow at the bottom right of the logo means the account has
  a limit reset available. The arrow appears even before you hit a limit.
  Each meter opens that login's live limits, reset times, and extra usage or rate
  limit resets, with the Fable limit as a main bar for Claude. A Cursor
  or Copilot meter opens that provider's own popup: its name and logo, its
  limits and plan, and a cell that opens the account in Settings. Right-click a
  usage meter for Extensions and Accounts. Click the same
  usage meter again to close its dropdown. Click another dropdown's
  button to close the current dropdown and open that one in a single click.
  Clicking outside, including in
  Session Chat, closes usage dropdowns. More model
  limits starts collapsed. Codex and Claude popups both show a Rate limit
  resets row when the provider has granted the account free resets (for
  Claude, promotions such as a model-launch reset). Click the count to list
  each reset with its expiry date, click Use beside one, then Reset to confirm:
  Ghostex uses that reset right away, without opening a terminal, and the
  limits refresh in the dropdown. For a Claude account, Ghostex also reads
  the new limits off Claude Code's own usage screen before it says the reset was
  used (this takes about 10 seconds), so the dropdown, the sidebar meters and
  Settings > Accounts show them at once instead of waiting for the next usage
  check. Click "Updated …
  ago" at the top of a Claude or Codex dropdown (its tooltip is Refresh now) to
  read that account's limits again at once. Using a reset can't be undone; if your usage
  doesn't need a reset yet, nothing is used. When a saved account's banked
  reset expires within 3 days, and again within 24 hours, a red notification
  appears in the Notifications bell (once per reset, also after a restart) and
  as a system notification; click it to open that account's usage dropdown,
  or Settings > Accounts when the account has no usage button. Turn the
  system notification off with Warn before a banked usage reset expires in
  Settings > Notifications; the bell row stays. Each provider on Settings >
  Accounts has Auto-redeem expiring resets (off by default): Ghostex then
  automatically uses a banked reset 5 minutes before it expires, so it
  isn't lost, as long as Ghostex is running then (a Claude reset that only works at a limit is used then only at
  a limit). If that fails, Ghostex tries again until it expires and shows the
  failure in the bell. Under it, Also use it
  when I hit a limit (off by default; shown with the Accounts page's Power User Flags) also uses a reset right away when the
  account hits a usage limit in the reset's last 24 hours, unless the limit
  resets on its own within 30 minutes. Each automatic use appears in the
  bell (`claudeAutoRedeemExpiringResets`, `codexAutoRedeemExpiringResets`,
  `claudeAutoRedeemResetsAtLimit`, `codexAutoRedeemResetsAtLimit`,
  `resetExpirySystemNotifications`). Shared history stays visible
  below: today's, yesterday's, and the last 30 days' token totals with a daily
  trend. History combines conversations across accounts of the same provider
  on that computer, counts shared copies once, and includes cached tokens.
  Claude and Codex histories stay separate. Switching account buttons changes
  the live limits; the shared history remains the same. Totals come from saved
  conversation logs, so they may omit usage whose logs are missing.
- **Usage** shows Claude, Codex and Antigravity usage from this computer and every
  connected computer together, in the main area where the chat shows: the side
  panel and the Commands pane step aside and the sidebar stays as it was. Open it with the line chart at the rail's foot
  (third from the bottom, over the Account usage switch; pinned by default, unpin
  it from its right-click menu and pin it again from ⋯), **Open Usage** in
  Commands, or a hotkey you set for **Open Usage** in Settings > Hotkeys (none by
  default); the same opens and closes it, and so do Escape, another page from the
  rail or opening a session, which bring back what was there before. Pick Limits, Cost or Tokens at the top, and for
  Cost and Tokens, Today (by hour), 7, 30 or 90 days on the left (keys L, C and T; Usage opens on Limits). Cost is what the same tokens would cost at
  the public API prices, also on a subscription. While computers are read, the top
  bar says so after the dates ("Reading 2 computers…", then "1 computer not read"
  if one couldn't be counted); hover it for each computer's figure as it is
  counted, with Update for a computer whose Ghostex is too old and Try again for
  one that didn't answer. While a computer is still being read, its figures from
  last time show with a note that they aren't the latest yet. Below are the total and sessions,
  a row per agent, a line per agent on the chart (hover for each
  day's figures), token totals with cache savings, cost or tokens by type, and a
  breakdown by model, day or computer; click a model for its card (cost, tokens,
  price per million tokens, cache hit). A model the public price list lacks shows
  as Unpriced: set your own prices per million tokens under Set price, saved on
  every computer. Filter Cost and Tokens by computer and by agent. Limits shows
  each account once, however many computers read it, as a card listing every
  limit the same way (from the newest reading any computer has): its name, a bar
  that fills with what is used, the % used and when it resets, with the account's
  limit resets left at the bottom. The chevron beside "N limit resets left" opens
  the account's resets, each with when it expires and its own Use; Use asks "Use
  this reset now?" in place, saying which limits it clears, when they would reset
  by themselves and how many resets are left after it, and Reset uses it (also on
  the phone). The accounts closest to a limit come first until you drag a card
  onto another to move it (hold a card, then drag, on the phone); the order is
  kept on the computer, so its app, the phone and other computers show the
  cards in the same order, and a new account goes at the end. A
  limit 85% or more used gets a full bar and a bold number, a used-up one reads
  "Used up", and an account whose limits couldn't be read has Try again. With CLIProxyAPI the same
  Usage opens, and the hub's accounts show under Limits. Usage counts the
  records each agent keeps on each computer, nothing else: Claude, Codex,
  Antigravity, OpenCode, Grok Build, OpenClaude, Pi, OMP, Kimi Code, Command Code,
  CodeBuddy, DeepSeek Harness, ZCode, Hermes, Empryo, Amp, Cursor, Copilot, Goose
  and Mux, each listed once a computer has its records. Cost is the public API
  price for every agent; for a model with no public price, the cost the agent
  recorded itself is used (Grok Build, OpenCode, Pi, OMP, Command Code, Hermes,
  Empryo, Copilot, Goose and Mux record one; a recorded cost of 0 counts as $0
  only for a local model Empryo runs, such as LM Studio or Ollama, since the
  other agents also write 0 when they have no price), and a model with neither
  shows as Unpriced. ZCode and Hermes delete old records themselves, so their older
  days count only from what Ghostex read while it was running. On the phone, the Usage button in the
  bottom bar opens Usage full screen, and a usage pane (and its full screen) has Limits, Cost and Tokens at the top: Limits is the accounts'
  limits, and Cost and Tokens show the same numbers as the computer's Usage, for
  every paired computer together, with a Computers card at the top that shows each computer as it is read. Press and drag on the chart to read a day, and
  tap a model to see its details and set its price. Each pane opens on the tab
  it showed last, and on Limits the first time.
- An extension you install from Settings > Extensions opens where it says on its card. A view
  extension (Canvas, Tower) gets a view tab in the view picker. A terminal-pane
  extension, such as Lazygit, opens its command in a terminal split beside the
  focused pane (or a new tab: Open location on its Settings page), in the active
  project's folder. Every enabled extension that opens on its own (terminal panes,
  views, modals) is an **Open <name>** row in Quick Access's Commands (type its name),
  and is listed under Extensions in the rail's ⋯ menu; a pinned extension also has its
  icon in the work area header. A newly installed terminal-pane extension starts
  pinned; turn **Pinned** off on its Settings page to remove the icon. A
  terminal-pane extension needs its command on this computer (Lazygit needs
  `lazygit`): when it is missing, opening the extension says so, and on a Mac with
  Homebrew its **Install with Homebrew** button runs `brew install <command>` in a
  new terminal; open the extension again once it finishes. Terminal-pane extensions
  run only for local projects. Only you install extensions, in Settings >
  Extensions, which shows what each one may do first; agents and the CLI can't
  install one, turn one on or give it a permission. To install one you made or downloaded
  yourself, use **Install from folder…** on the Extensions page's Installed tab: pick its folder,
  then tick each permission you give it (nothing is ticked at first; it gets nothing
  you leave unticked) and Install. An extension can ship a skill for your coding
  agents: its install card then asks **Also install its skill for your agents**
  (unticked at first). The skill goes where Ghostex's own skills go, an update
  refreshes it, and uninstalling the extension removes it; it never replaces a
  skill of the same name you already have, and says so instead.
  An agent can open an installed, enabled extension's view in the side panel of its
  project, for example a phone mirror when it starts testing on a device:
  `ghostex extensions open <id>` (or `--session <ref>` for another session's project).
  It asks first: unless you let agents open pages
  without asking (Settings > Browser, or Always on the toast), you get a toast with
  Open and Always first, and `--background` only adds the view's tab without showing
  it. A view already in front needs nothing, and your own terminal opens it at once.
  An extension's own server can do the same for its own view only, when you gave it
  **Open its view in the side panel** (`views.open`) on its install card. Each
  extension is either for the project you are in (Mobile Emulators, Storybook,
  Prerender Buddy, Lazygit) or app-wide (Tower, btop, and the sidebar extensions).
  A project extension lives in the work area header only: when you install or turn
  it on it is pinned there at once; right-click it and choose Unpin from header to
  take it away (it stays unpinned until you turn the extension off and on again, or
  set `pinned=true` with the CLI below), and the header's ⋯ pins it back. An
  app-wide view extension you install or turn on is pinned to the rail instead, and
  with the rail on every enabled app-wide view extension is a row in the rail's ⋯
  menu under Extensions: pin it to keep its icon on the rail, and a click opens or
  focuses its view in the side panel. Turning the extension off or uninstalling it
  takes the icon away. CLI: `ghostex extensions list`, `ghostex extensions open <id>`,
  `ghostex extensions state <id> --set pinned=true`.
- **Claude** is a built-in extension, off by default: turn it on with its switch
  in Settings > Extensions > Built-in to use claude.ai inside Ghostex.
  It adds a Claude button to the rail (the column of icons at the window's left).
  Clicking it turns Claude on: claude.ai takes the whole window, from any
  project, and the sidebar, the side panel and the Commands pane are hidden.
  The rail's Claude button stays lit while Claude is on so you can turn it off
  there, and the header no longer names the project and session you were in.
  Claude never gets a tab in the side panel; you can still open the side panel
  beside it (the Browser and every other view work there as usual), and bring
  the Commands pane back with its usual button and shortcut. Showing the
  sidebar (Toggle sidebar or Cmd+B) turns Claude off and takes you back to
  where you were before it, like switching back to a Space and project: the
  same Space, project and session, with the sidebar, side panel and Commands
  pane as they were. Pointing at the window's left edge only peeks at the
  sidebar and leaves Claude on; clicking the Claude button on the rail turns it off.
  Opening any session also turns it off: a sidebar click, Quick Access, a
  notification, a new agent, a session shortcut, or switching to it from the
  phone or `ghostex focus`. Turned off with the Claude button or by opening a
  session, the panels come back as they were and anything you opened while
  Claude was on stays open.
  Claude stays on after a restart. Picking Claude in the side panel's Open a
  view picker turns it on too. Each saved Claude account (Settings > Accounts)
  keeps its own claude.ai sign-in, the same one its cloud sessions use, and the
  bar above the page shows the account you are on (a green dot once it is
  signed in): click it to switch accounts, sign the current one out of
  claude.ai, or open Manage accounts. Ghostex remembers the account you
  picked. When the account is not signed in to claude.ai (the first time, or
  after its sign-in ran out), the page says which email to sign in as; a page
  signed in as a different email than its account offers **Sign in as** the
  right account. With no saved Claude account, the page uses one shared
  sign-in. Setting: `claudeWebHidden`.
- **Codex Web** is a built-in extension, off by default: it opens Codex on
  chatgpt.com inside the Ghostex desktop app, in the sessions column's place.
  Turn it on in Settings > Extensions > Built-in, then click **Codex Web** on
  the sidebar rail (or find it in the rail's ⋯ menu under **Agents**). Click
  it again or open a session to go back. The bar above the page switches
  between your saved Codex accounts (Settings > Accounts), each keeping its own
  chatgpt.com sign-in; its menu also signs the page out of ChatGPT. With no
  saved Codex account the page keeps one sign-in. These web sign-ins never
  touch your Codex CLI logins or Native Codex chats, and turning the extension
  off keeps them. Setting: `codexWebHidden`.
- **Hermes Web** is a built-in extension, off by default: it opens the
  Hermes Desktop workspace from your local Hermes gateway
  (`http://127.0.0.1:9120/`) inside the Ghostex desktop app, in the sessions
  column's place. Turn it on in Settings > Extensions > Built-in, then click
  **Hermes Web** on the sidebar rail (or find it in the rail's ⋯ menu under
  **Agents**). Click it again or open a session to go back. To sign in, run
  `hermes webapp --no-open` in a terminal yourself (it can start or restart the
  Hermes gateway, so Ghostex never runs it), copy the one-use link it prints
  and click **Paste sign-in link** in the bar above the page within a minute;
  if the gateway asks for a password instead, sign in on the page. Hermes picks
  its profiles inside the page. The sign-in is kept when you turn the extension
  off, and Hermes bots are separate. Setting: `hermesWebHidden`.
- **Grok Bot Embed** is a built-in extension, off by default: turn it on with its switch
  in Settings > Extensions > Built-in to use grok.com inside Ghostex. (Not Grok Bot
  Integration, which lets a bot in the Grok Bot app control your agents: see "Grok Bot".) It adds a
  Grok Bot button to the rail, and works like Claude:
  clicking it turns Grok Bot on and grok.com takes the whole window, the same way
  (the hidden panels, the header, showing the sidebar or opening a session
  turns it off). With Claude on, clicking Grok Bot switches to Grok Bot in place, and
  back. Grok keeps several logins apart: each login has its own browser
  profile, so its grok.com sign-in, cookies and history never reach another
  login's. The bar above the page shows the login you are on: click it to
  switch logins, **Add another login** (a new, signed-out login named Grok 2,
  Grok 3 and so on), or **Manage logins…**, which opens Settings > Grok Bot Embed (the extension's own
  page, under Extensions while it is on, `ghostex settings open --tab grokWeb`), where
  **Grok Bot logins** renames and removes them (removing one signs it out). Ghostex remembers the login you picked. The bar's house button
  goes back to the start page and the arrow reloads the page. The page opens on
  grok.com; to open a page of your own instead, such as one of your Grok bots,
  put its address in **Grok Bot start page** on the same Settings page (one start
  page for every login; left empty, it opens grok.com). Ghostex never reads
  the Grok page, so the bar shows no signed-in dot or email. Settings:
  `grokWebHidden`, `grokWebStartPage`, `grokWebLogins`.
- **Session notes** is a built-in extension, off by default: turn it on with its
  switch in Settings > Extensions > Built-in to attach a note to an agent
  conversation, such as what to do next when you come back to it. Then
  right-click a session and choose **Note** (or use its hover button, or
  Option+Cmd+N on macOS for the focused session), or pick **Note** in the chat's
  More actions (under More) or the terminal's More actions; a session with a note shows a small dot on
  its card, the note in its tooltip and a "1" beside Note. The note
  belongs to the conversation, so it is still there after you close the
  session and resume it, and the phone app shows and edits the same notes.
  Turning it off hides all of that, here and on the phone, and keeps every
  note you wrote for when you turn it back on. Setting: `sessionNotesHidden`;
  CLI: `ghostex session-note read --session-id <id>` and `ghostex session-note
  save --session-id <id> --note '<text>'` (only while it is on).
- Settings > Open In chooses which apps appear on session and project Open In
  menus and adds custom open targets. Open In is a built-in extension, on by
  default: switching it off in Settings > Extensions > Built-in removes the
  header's Open button, the Open In page and the Open In rows in Quick Access
  and menus, and keeps your apps and custom targets for when you turn it back
  on (`openInTitlebarButtonHidden`).
- Settings > Integrations > Agent skills installs the one Ghostex skill,
  Ghostex (it used to be called Ghostex Agent Guide), and shows whether it is
  installed, with Update and Uninstall. Type `/ghostex` (`$ghostex` in Codex)
  and the agent reads `ghostex agent-guide`, which says what Ghostex can do and
  which guide to read. Every guide is built into the `ghostex` command, so it
  always matches your Ghostex: `ghostex --help` and `ghostex <command> --help`
  for the commands, `ghostex help guide` for Ghostex Help, `ghostex visual guide
  visuals|forms|pages` for Ghostex visuals, forms and Live pages, `ghostex
  secret guide`, `ghostex agents guide`, `ghostex board guide`, `ghostex
  browser --help`. Ghostex's other skills (Ghostex
  CLI, Ghostex Help, Ghostex Visuals, Ghostex Agents, Project Board Beads,
  Ghostex Computer Use, Ghostex Browser Use, Ghostex SpaceO, the coordinator
  and GBot playbooks and the rest) are retired: copies Ghostex installed
  earlier are removed when Ghostex starts, and their `install-skill` commands
  only say the skill is retired. The skill is installed once, in
  `~/.agents/skills`; agents that do not read that folder (Claude Code, Kiro,
  Droid, Hermes and others) get a link to it in their own skills folder, so
  every agent uses the same copy. Only agents you have get the link (their
  folder, such as `~/.kiro`, already exists); Ghostex never makes a folder for
  an agent you don't use. Under an installed skill, one line per agent on the
  computer (Claude Code, each Claude profile and Claude Swap account, Codex and
  the rest) says Installed or Can't see it; Fix links the skill into that
  agent's skills folder (on the phone, the same lines are on Edit machine). No
  agent picks the Ghostex skill up on its
  own: it works only when you type `/ghostex`. An extension's skill that
  agents may pick up by themselves, such as Work items, is kept at
  `user-invocable-only` under `skillOverrides` in Claude's settings and turned
  back on for the sessions Ghostex starts. A value you set there yourself is
  left alone. When the computer is
  online the Ghostex skill is downloaded from the Ghostex GitHub repository, so
  fixes arrive between releases, and an installed copy is refreshed
  automatically each time Ghostex starts; a copy an older Ghostex left in an
  agent's own folder is replaced by a link then. Offline installs use the copy
  inside the app.
- Settings > Computer Use (right after Browser Use) is where you install,
  update and allow the tools that let agents use the apps on your computer
  (`ghostex settings open --tab computerUse`). Its Computer use on your
  screen section holds everything for Fast Computer Use, Trycua's open-source driver (the `trycua/cua` link next to its
  name opens the project on GitHub): its install row, then its permissions.
  Installing it also installs Trycua's cua-driver skill (`cua-driver skills
  install`), which agents read for pages in Chrome, Edge or an Electron app
  and for desktop apps (type `/cua-driver`); if that skill is missing, the row
  shows an Install skill button. Ghostex installs it without adding it to
  Claude Code's, Codex's or Cursor's own settings as a tool server, so a new
  chat never starts it by itself. On a Mac, Install opens Cua Driver's own
  setup window next, where you allow Accessibility and Screen Recording. No keyword starts it on its own: in a chat,
  add the Computer use Boost to the message (or type * and pick it), then say
  what to do; the info icon beside the row's name opens a popup that says
  this too. It reads the screen, often with a
  screenshot, to choose and check each step, so it uses many more tokens than
  usual. For a website, the Browser use and Embedded Browser use Boosts read
  the page as text and usually cost less.
  Every update of the driver (this row, the Updates page, Update all or an
  automatic update) also refreshes the cua-driver skill to match the new
  driver while any agent still has it, fetching it again if an earlier
  refresh failed; an update never adds it back once you removed it from
  every agent, while Install and Reinstall always add it.
  If cua.ai does not answer on your network (Mac, Linux or Windows), the installer (and the update and
  uninstaller) is fetched from Trycua's GitHub repository instead, with no
  action needed; the driver itself always downloads from GitHub releases.
  Once it is installed, its
  row shows an update button when a newer release is out (on a Mac), or a
  check mark when it is up to date (click it to check again), a reinstall
  button that runs the official installer again, and an uninstall button
  that removes Fast Computer Use but keeps its Accessibility and
  Screen Recording permissions. Hover them to see the installed and latest
  versions.
  On an Apple Silicon Mac with macOS 14 or later, the Computer use on a hidden
  screen section holds SpaceO and its permissions.
  If Fast Computer Use isn't listed in macOS permissions, click + and add
  /Applications/CuaDriver.app. During a Grant it restarts by itself once macOS
  has both permissions, and its Needs restart row has a Restart Cua Driver
  button, which ends what agents are doing with it right then. If it is
  already on but the row stays Not granted, the entry is out of date: select
  it, remove it with the minus button, and click Grant again.
- Settings > Browser Use (right after Integrations) is about how agents use
  websites (`ghostex settings open --tab browserUse`). Its Your own Chrome
  section shows whether OpenCode Browse (below) is set up on this computer:
  Set up in terminal opens a terminal with Browse's installer typed in for
  you to run, and once it is set up, Pair browser types `browse pair` and the
  trash button types `browse uninstall` (on Windows, Setup steps opens Browse's
  own instructions instead). The Browser view's Lend to Agent menu ends with
  Use your own Chrome…, which opens this section. Its Embedded browser section
  points to Settings > Browser, which holds the Chromium runtime (CEF); agents
  control Ghostex's browser panes with `ghostex browser` (`ghostex browser
  --help`).
- OpenCode Browse (websites in your own browser) lets agents use your real,
  signed-in Chrome (or Edge, Brave, Arc, Helium, Vivaldi, Opera, Chromium, or
  Firefox through `browse firefox`): they open background tabs of their own,
  in a collapsed tab group, with the logins you already have, and leave your
  other tabs alone unless you lend one with Browse's toolbar button. When a
  person is needed (a login, 2FA, a payment), the agent hands the tab back:
  a small card on the page waits for your Continue. It is free and open
  source (MIT) from Anomaly, the makers of OpenCode, needs no account, and talks only to
  your own computer. Ghostex does not install it itself: Settings > Browser
  Use shows whether it is set up and types its commands into a terminal for
  you; the Browser use Boost sends a website task to it, and Computer use stays
  on Cua Driver for desktop apps. To set it up on a Mac or Linux, run `curl
  -fsSL https://opencode.ai/browse/install | bash` in a terminal (Windows:
  `irm https://opencode.ai/browse/install.ps1 | iex` in PowerShell; Browse's
  Windows program is unsigned, so Smart App Control may block it). Its
  installer asks which agents to add it to (Claude Code, Codex and the others
  it finds start checked) and writes Browse into each one's own MCP settings,
  so it works in those agents inside and outside Ghostex. It then opens the
  Browse extension in the Chrome Web Store: add it to the Chrome profile you
  use every day, and the installer pairs it by itself. If pairing didn't
  happen, run `browse pair`, which prints a one-time code (good for 10
  minutes): open Extensions, Browse, Options, click Pair with a code, enter
  it and click Connect. Restart any agent that was already running so it
  sees Browse, then try "open news.ycombinator.com and tell me the top
  story". `browse status` shows whether a browser is paired. In your
  everyday profile an agent acts as you: it can do what you can on any site
  you are signed in to, a page it reads may try to steer it, and code it
  runs in a page runs as you. Browse refuses clearing your data and closing
  the browser, keeps agents to their own tabs and limits cookies to a tab's
  own sites, and an agent can open a tab limited to Allowed sites, but that
  is a guardrail, not a wall: ask for the sites you want and watch what it
  does. Browse updates itself hourly from its release service; to choose
  updates yourself, pick Tell me under updates on the extension's options
  page, run `browse update --mode notify`, or set
  `OPENCODE_BROWSER_AUTO_UPDATE=notify` in the environment you start agents
  from. `browse uninstall` removes it from every agent it was added to;
  remove the extension from your browser to finish. Install and pairing
  steps: https://github.com/anomalyco/browse#install and
  https://opencode.ai/product/browse.
- Settings > Integrations > Tools lists the tools Ghostex can install for you
  when something you set up needs them: Node.js and npm, uv, Homebrew (Mac),
  System tools (curl, certificates, unzip and git on Linux), Beads, the
  GitHub and GitLab CLIs, and Hex (the dictation app Dictate's Hex engine uses:
  on a Mac Ghostex downloads Hex.app from Hex's release service, checks its
  checksum and Hex's code signature and puts it in Applications, replacing an
  older Hex there; on Linux and Windows it runs Hex's own installer). Each Install button installs with one click and its
  tooltip says exactly how. When you already have a tool (for example Node.js
  from nvm or Homebrew), Ghostex uses yours and shows it as installed by you;
  otherwise it downloads the official release, checks its checksum and keeps
  it in its own tools folder, added to the end of your PATH. Beads (`bd`) and
  the GitHub and GitLab CLIs are linked into `~/.local/bin` instead when that
  folder is on your PATH (never over a `bd`, `gh` or `glab` of your own), so
  terminals and agents that are already open find them at once. If a tool
  Ghostex installed can't be found by name in a new terminal, its row is not
  shown as installed and Install puts it back on your PATH. Homebrew asks for
  your Mac password once; Linux system tools ask for your password once, or
  open a terminal that asks for it where there is no password dialog (WSL).
  Tools Ghostex installed get Update (or a check mark to check again),
  Reinstall and Uninstall buttons, and installing an agent that needs npm
  installs Node.js first on its own. When an install of Fast Computer Use, SpaceO, Hex or an agent CLI fails (in Settings, setup or on the
  phone), Run in terminal opens a terminal in No project with its install command
  typed in, so you can run it yourself and answer what it asks (macOS and
  Linux).
  The Gemini API CLI row installs Google's `gemini-api` (from its GitHub
  release archive, checked against the published checksum, linked into
  `~/.local/bin` like `gh`) only when you click Install. It lets any agent call
  Gemini from the shell on your own Gemini API key, which Google bills
  separately from a Gemini subscription. The (i) beside its name (shown when
  the pointer is on the row) opens a short explainer: a table of what
  Antigravity CLI already does on your Gemini plan with no key (questions about
  local PDFs, images, audio and video, transcripts and SRT captions, making and
  editing images, background research while the session is open) and what
  `gemini-api` adds with a key (questions about a YouTube video by its link,
  Gemini voiceovers including two speakers, music, short video, and Deep
  Research jobs fetched later by id), then how to start: run
  `gemini-api configure` once to add your key (it stores the key itself; Run in
  terminal types it into a No project terminal), after which any agent can use it.
  Ghostex lists a Gemini API CLI update only when its minor or major version
  goes up; patch releases are never listed, and install quietly when its Update
  automatically switch is on in Settings > Updates. Command:
  `ghostex shown-command open geminiApiConfigure`.
- Connectors link a workspace to your apps (Gmail, Google Calendar, Slack,
  Notion, GitHub, Linear, Outlook and many more) through Composio. Connectors
  is in beta and off by default: switch it on in Settings > Extensions >
  Staff picks or Beta (or run `ghostex settings set connectorsHidden false`). Switching
  it off again (`ghostex settings set connectorsHidden true`) removes its page
  and its apps from agents, and
  `ghostex connectors` refuses until you turn it back on; your sign-ins and
  connected apps are kept. If `ghostex connectors` is still not in `ghostex
  --help` with it on, this version of Ghostex does not have Connectors yet. Sign the
  workspace in to Composio once with `ghostex connectors sign-in` (it opens
  your browser), then connect each app with `ghostex connectors connect
  <app>`, for example `gmail`. For Discord, connect `discordbot`, not
  `discord`: Composio adds its own bot to the server you pick, and agents can
  then list that server's channels and read the messages and threads the bot
  can see (`discord` only signs in as you and can't read messages). Composio's
  bot asks for wide permissions; if agents only read, you can cut its role
  down to View Channels and Read Message History in Discord's Server Settings
  › Roles. Each workspace has its own Composio sign-in
  and its own connected apps, so work apps stay in your Work workspace; while
  Workspaces is off, everything belongs to Personal. The sign-in stays on this
  computer, sealed with a key kept in the system keychain; if it can't be read
  anymore, Settings › Connectors and `ghostex connectors status` say so, and you
  sign in again. To drop one app without signing the workspace out, press
  Disconnect next to it in Settings › Connectors or run `ghostex connectors
  disconnect <app>`, for example `linear`; the workspace's other apps stay
  connected. `ghostex connectors status` shows every workspace's sign-in and
  apps, asking Composio first, so an app connected or disconnected on
  Composio's own dashboard shows up there, and when Settings › Connectors
  opens, without a refresh. `ghostex connectors tools`
  lists the Composio tools, and `ghostex connectors call <tool> --args
  '<json>'` runs a tool that only reads, such as `GMAIL_FETCH_EMAILS`;
  anything that would send, post, create, edit or delete is refused.
  `ghostex connectors sign-out` removes a workspace's sign-in. Every command
  takes `--workspace <name>` (inside a chat, the chat's own workspace without
  it), and `ghostex connectors help` lists them all.
  Any agent can set connectors up for you: ask it to "connect my Slack" or
  "set up Linear for my agents". `ghostex guide connectors` (also `ghostex
  connectors guide`) says the best way for each common service and why;
  `ghostex connectors how <service>` says where a service stands and the best
  way in this workspace, `ghostex connectors setup <service>` does it,
  `ghostex connectors check` says what works and how to fix the rest, and
  `ghostex connectors open <section>` opens the matching section in Settings › Connectors
  (map, services, composio, executor, cli or rules). The sign-in itself is always
  yours, on the service's own page: inside a chat the agent puts it above
  the chat box as a to-do with the link (`--wait` waits for it and clears
  the to-do), and no agent ever asks for or types a password. Agents may add
  the services Ghostex knows, connect apps, start sign-ins, sign a
  connection in again, pick the main computer and check; adding a server by
  its address, the rules, removing a connection or app, signing out, a
  Claude login's own connectors and Executor's install, self-hosted address
  and This computer stay yours in Settings › Connectors. Settings › Connectors
  opens on what your agents can use: **Needs attention** lists anything
  broken, **Shared with all agents** the apps Ghostex shares, and **Built
  into your agents** each agent that brings connectors of its own (a Claude
  login's claude.ai connectors, the servers in an agent's own settings).
  Open an app to see which agents can use it and how it's shared, with
  Disconnect, Sign in again and Remove there; open an agent to see what it
  brings and which shared apps it gets. **Connect app** recommends a setup
  for each app and marks the ones already shared **Added**. **Approvals and
  sign-ins** holds the workspace's Ask, Allow and Never choice, **Rules for
  single tools**, and **Sign-ins** for Composio, Executor, GitHub CLI and
  Google Workspace CLI. For a server found in an agent's own settings,
  **Share with all agents** connects the service once for every agent; the
  agent keeps its own copy, and both load. Ghostex does not edit the
  agent's settings.
  The phone has the same page: pick a computer, then Needs attention,
  Shared with all agents and Built into your agents. **Connect app** shows
  the recommended setup, and supported Composio apps open in the phone's
  browser. Rules and computer sign-ins stay on the computer.
  `ghostex connectors map` prints the map.
  When a Claude login already has the app, both copies load: the login's
  own claude.ai connector and the shared one. To set up a separate
  connection for another login, open
  the app and choose **Add on claude.ai**. Ghostex opens claude.ai's connector
  page in each login's own browser, one login after another; connect the
  service there, come back to Settings, and Check confirms it landed before
  the next login's page opens (Skip and Stop are there too). For a service
  with its own server, Sign in with a Claude chat instead adds that server to
  the login and opens a Claude chat in a pop-up that walks you through
  signing in. `ghostex connectors check-login <account id> [--service <key>]`
  reads which connectors a login has.
  A running chat picks up connector changes on its own: the hub's tools
  update in place, and when its login's claude.ai connectors or added servers
  change, an idle chat reloads quietly while a busy one shows "Connectors
  update after this reply" and reloads right after. Session details ›
  Connectors has Reload connectors to do it now, and so does
  `ghostex connectors reload <session>`.
  The rules, Executor's Install, Sign out, self-hosted address and This
  computer, removing a connection, disconnecting an app and signing out
  change only in Settings › Connectors in the Ghostex app on this computer
  (or on your phone), as pairing codes do: agents and the `ghostex` CLI can
  read them but not change them.
- Agents use connectors on their own: Ghostex is the hub, so every Claude
  and Codex session, and every Antigravity, Grok Build and OpenCode chat
  (Native chats only for these three: their terminal versions can't take a
  tool server for one session), that starts or resumes while Connectors is
  on gets its workspace's connector tools (Composio's, its services' own
  servers' and, once the Executor CLI is signed in, Executor's), so you can just
  ask an agent to read your mail or file a Linear issue. Apps connected
  later reach running sessions within seconds. Reads run at once. Before an
  agent sends, posts, creates, changes or deletes anything, Ghostex shows a
  card in that session's chat: Approve, Always allow (stop asking for that
  tool in this workspace) or Deny, and the session shows waiting on you in
  the sidebar until it is answered; a card nobody answers ends after 30
  minutes (14 for Executor, whose own approval ends at 15). Every Executor
  tool call (`executor_call`) counts as one that may change something, since
  Executor doesn't say beforehand which tools only read, so it asks until you
  pick Always allow for that tool, and the card shows the call's whole input
  (long values shortened, saying so). A program an agent runs through
  Executor (`executor_execute`) follows the rules for every app and tool it
  names: with Ask its card shows the program's code first, with Never it
  doesn't run. Ghostex refuses a program that uses Executor's own app or
  reaches apps without naming each one, as `tools.<app>.<tool>(…)`. An
  Approve answers one step: a later step that asks again shows another card.
  `ghostex connectors rules` shows what a
  workspace does with such calls, and `ghostex connectors rule <tool|all>
  <ask|allow|never|default>` changes it, for example `rule all never` so
  agents in that workspace can only read, or `rule GMAIL_SEND_EMAIL allow`
  (on a computer where the Ghostex app holds no owner key yet; otherwise
  change rules in Settings › Connectors).
- A workspace can also have its own GitHub CLI (`gh`) and Google Workspace
  CLI (`gws`) sign-in, so work agents act as your work accounts:
  `ghostex connectors gh sign-in` (or `gws`) opens the sign-in page in your
  browser (for `gh`, enter the code it shows), and Claude and Codex sessions
  that start or resume in that workspace use it instead of your usual
  sign-in; your own commands in the terminal keep your usual one.
  `ghostex connectors gh` shows it and `ghostex connectors gh sign-out`
  removes it. `gws` needs your own Google Cloud OAuth client: by default the
  one your usual `gws` uses (set up once with `gws auth setup`), or one just
  for this workspace with `ghostex connectors gws client
  <client_secret.json>` (or Choose client… in Settings › Connectors; `default`
  or Use usual goes back). An Internal client only signs in accounts of its
  own Google organization, so a personal Gmail needs an External one. This is
  part of Connectors and also experimental.
- Services' own MCP servers are a third way: Linear, Notion, Atlassian (Jira
  and Confluence), Sentry, Supabase and Stripe, or any other remote MCP
  server by its https:// address. Settings › Connectors › Connect app lists the services Ghostex knows, each with the way that works
  best for it: a browser sign-in to the service's own server, signed in once
  for every agent in the workspace; GitHub through the GitHub CLI sign-in
  above; Figma, Vercel, Gmail, Google Calendar, Google Drive, Discord and
  Telegram through Composio; and Custom MCP server for an address. Slack
  shows two ways: connect Slack in each agent's own connectors (Claude's,
  Codex's or Antigravity's) with your company's Slack, or connect it once
  for every agent through Composio when your Slack admin approves
  Composio's Slack app. Each connection can have a name, so two connections
  to one service stay apart (Linear · acme and Linear · clients); the
  workspace owns it, whatever account runs a chat there. The sign-in stays on
  this computer, sealed like Composio's, and renews itself; when a service
  stops accepting it, the connection shows Sign in again. Agents find the
  servers' tools with `mcp_search_tools` and run one with `mcp_call_tool`;
  tools the server marks as only reading run at once, anything else follows
  the workspace's rules and cards. `ghostex connectors list` shows a
  workspace's connections, `ghostex connectors add <service|url> [--name
  <name>]` adds one and opens its sign-in, `ghostex connectors reconnect
  <name>` signs it in again and `ghostex connectors remove <name>` removes
  it. Agents can add the services Ghostex knows; a server by its address is
  added in Settings › Connectors, and removing one is yours there too (or
  from a terminal outside Ghostex on a computer where the app holds no
  owner key yet). The map shows each connection by its name.
- Ask for Executor from a chat running on your main computer for connectors.
  Check its name and ID with `ghostex connectors main`. For local apps run
  `ghostex connectors executor setup --server-id <id> --local`. Confirm the
  computer and all-workspace change with your device lock in the Ghostex app on
  an owner computer (the phone can't approve this yet). Deny cancels. The
  request expires in ten minutes.
  If Executor 2 is missing, run setup without a mode for a separate signed
  installation, then ask for Local. Only use `--hosted` for executor.sh.
- Executor and Composio are separate ways to connect apps. Ghostex uses the
  computer's Executor 2 CLI from PATH or its installer folder. Choosing Local
  pins Ghostex to this hub's loopback service for all workspaces. It starts
  when needed and may download dependencies. No hosted login is needed.
  Existing hosted credentials stay in place for other CLI clients. Stopping
  local use can restore the hosted account. Check `local`, `usable` and
  `appsError` with `ghostex connectors executor status`. A local dashboard
  address only works on the hub itself.
- Hosted Executor uses the computer's shared CLI sign-in. Match the code on
  executor.sh and select Model for approvals. Signing out of a hosted account
  also signs out other users of this CLI. Local and hosted apps and provider
  accounts are separate. Add them in Executor. Agents use Ghostex's
  `executor_*` tools, so Ghostex's cards and rules answer Executor's
  approvals. `ghostex connectors executor` shows the CLI's version, sign-in,
  approval mode and apps. Hosted accounts need Model approval mode. Apps the old built-in Executor had are listed once, so you can add
  them again in Executor; their data is deleted after 30 days or with Remove.
  Rules set for the old built-in Executor's tools were dropped when Ghostex
  moved to the CLI, so they don't carry over to an app of the same name.
- With more than one computer, one of them is the main computer for
  connectors and holds every connector sign-in (Composio and Executor), so
  you sign in once. Your other computers' agents send their connector tool
  lists and calls there over the link the computers already have (Settings >
  Devices > Saved computers); the card for a call that changes something still
  shows in the chat that asked, and that computer's own rules apply. On another
  computer, Settings › Connectors shows the main computer's sign-ins and apps,
  and a Composio sign-in started there opens in that computer's browser and
  finishes on the main computer. While the main computer is off or can't be
  reached, connector tools pause: an agent's call says so and to try again,
  and Settings › Connectors says it too. Pick it under Sign-ins › Main computer
  in Settings › Connectors, or with `ghostex connectors main auto|this|<computer>`;
  Auto, the default, uses the main computer
  picked in Settings > Sync, else this computer. `ghostex connectors main`
  shows the pick and whether it answers. A main computer on an older Ghostex
  can't hold connectors for the others, so they keep their own until it is
  updated. Workspaces are matched by name, so give a workspace the same name
  on each computer.
- Extensions, Dev servers and Resources are in the rail's ⋯ menu. Each opens a
  panel beside ⋯ that closes when you click away. Resources is
  available in every project. Resources shows real CPU and memory use across
  temp files, builds, apps and agents (shared memory counted once, heaviest
  first or by project) with one-click Stop build, Sleep idle, Clean safe files,
  Restart agent, Sleep, Snooze alerts 2h and Ask an agent…; Ask
  Ghostex Help in Commands lists sample questions, and picking one opens a Ghostex Help chat
  with the question staged so the user can edit it and press Enter. Dev
  servers lists the development servers running on this computer and on your
  remote computers. Extensions lists your installed extensions, and its
  Browse extensions… row opens Settings > Extensions, where each of these
  entries can be switched on or off; an entry switched off there is not listed
  in the menu. Settings at the end of the menu reaches that page too. There is
  no ⋯ button above the chat.
- Welcome to Ghostex is the onboarding that opens the first time Ghostex
  runs, one short screen at a time with a round Back arrow and Continue, and
  any explanation behind the info icon that shows when you point at a card or
  row. Welcome: a three-minute video of Ghostex (it plays in a window inside
  setup on macOS and Windows, and in your browser on Linux) and Skip for
  now. Customize
  how Ghostex looks: Auto, Light or Dark, a solid or glass window, and a row
  of the built-in themes of Settings >
  Themes; each pick changes the app at once. Pick your agents: big cards for
  Claude Code, Codex, Antigravity and Grok Build (marked "Formerly Cursor
  CLI"), each saying whether it is installed, and a More agents card under
  them that lists every other agent Ghostex supports. Pick one or more, and
  press the star on a logo to make that agent your default: new chats start
  with it (until a project remembers the agent you last picked there), Ghostex
  AI uses it. On first setup, the Background model (naming sessions and other small jobs) also uses
  that agent if supported. Setup keeps your saved Background model choice, including
  Off, and any model or effort you picked. If your saved agent is no longer
  available when setup resumes, Ghostex asks you to choose again.
  Continue turns every picked agent on. A "Setting your agents up"
  screen installs each one that is missing in turn (and adds it to your PATH
  when needed), with Try again and Run in terminal if an install fails, and
  Continue without it when you picked others. Setup checks sign-in for each
  agent. If a browser page opens, paste any code it gives you into the box.
  You can choose Open the page again or Skip for now. A saved account in
  Settings > Accounts counts as signed in. If Ghostex can’t check sign-in,
  choose Continue. The chat will ask you to sign in if needed.
  In Integrations & Permissions you can install Ghostex for agents. On a Mac,
  open System permissions and start with Notifications. Choose Options and
  Allow on the banner if you want alerts. Next, open Full Disk Access. Drag
  the Ghostex icon from the floating window into the list in System Settings
  and switch it on. Choose Later if your Mac offers it. Click Back to setup
  and grant Screen & System Audio Recording last. Switch on Ghostex or drag
  it into the list if missing. Quit and reopen when macOS asks. If both
  changes can wait, you only need to restart Ghostex once. Ghostex checks
  again and moves to Bring your chats when all three are granted. You can
  also close the sheet and continue without granting every permission.
  Under the cards, How agents ask lets you choose
  Ask for everything, Ask for risky things (recommended) or Skip permissions,
  the same choice as Settings > Permissions. Bring your chats to Ghostex:
  switch on the apps whose chats you want (Claude Code, the Claude desktop app,
  T3 Code, and the ChatGPT and Codex apps), pick Last 7 days, Last 30 days or
  All time, and Import brings them in from every account signed in on this
  computer, each into its project folder, the same as Import Chats. Ghostex on
  your phone: Get the app… shows a code for the App Store or, for Android, the
  app from GitHub, with both links (the Android app is also on Google Play:
  https://play.google.com/store/apps/details?id=io.ghostex); Pair… opens Connect a Phone as soon as setup ends (once an
  agent first replies, when there is no project yet). You're all set: three
  keys from your own keymap (Quick Access, Recent sessions, New chat), the
  anonymous usage data switch (see "Usage analytics" below), Start chatting
  and Back. Start chatting closes setup and opens a new chat with
  your default agent (in Main Hub on a new computer), ready to type in; with
  no project yet the button is Add a project and Add Project opens. Then
  Ghostex opens How Ghostex works. Click a sample prompt to preview the reply
  without sending anything. Scroll down to see how to start a regular thread
  or a coordinator. Short requests and screenshots show how to compare designs
  on a Live page, answer in the Inbox and follow up in the same chat.
  Escape or the X that shows when you point near the top closes the guide, and
  `ghostex debug show-modal ghostex-way` opens it again.
  If Ghostex quits during first setup, it returns to your last step, even
  after you add a project. Continue checks an interrupted install before
  trying again. Closing setup without a project leaves it unfinished and
  opens Add Project. Finishing or choosing Skip for now on Welcome stops
  automatic setup. Reopen it from Quick Access > Commands > Setup.
- The `ghostex` and `gx` commands are linked into a folder on your PATH, or
  into `~/.local/bin` when no other folder is writable (the usual case on
  Linux; never into a mise, asdf or other version-manager shims folder,
  `~/.cargo/bin` or `~/.bun/bin`). When the command is not usable, Settings >
  Integrations > Ghostex CLI says why under Command line tool. When
  `~/.local/bin` is not on your PATH, Repair adds the line that puts it there
  to your shell's startup file (`~/.zshrc`; `~/.bashrc`, plus `~/.bash_profile`
  on a Mac; `~/.config/fish/config.fish`; `~/.profile` for sh), once, marked
  "Added by Ghostex", and says which file it changed; open a new terminal
  afterwards. The row also shows the line with a copy button for adding it
  yourself: `export PATH="$HOME/.local/bin:$PATH"` (in fish,
  `fish_add_path $HOME/.local/bin`, run once).

## More than one window

File > New Window (Cmd+Shift+N, Ctrl+Shift+N on Windows and Linux) opens another
full Ghostex window, so you can put one on each monitor or macOS Space, for
example an agent testing something in one window while you work in another.
New Window is also in Quick Access's Commands tab and under Ghostex in the
sidebar's menu. A new window opens on the project and workspace of the window
you opened it from, with no session open, a little down and to the right of it.
The new-window button on a workspace's row in the workspace button's menu opens
that workspace in a new window, which starts the way switching to it does and
never shows a session or project from another workspace; drag
it to another screen or Space. Each window has its own sidebar selection,
sessions on screen, panes, view panel and views, Commands panel and Browser
tabs. Projects, sessions, settings, themes and hotkeys are shared: a session
started in one window shows up in every window's sidebar, and a setting changed
in one window applies to all of them. The same session can be open in two
windows at once: its chat stays live in both, and its terminal takes the size of
the window you last typed in or showed it in. Clicking a notification or a
session in the menu bar status menu goes to the window already showing that
session. Opening a session or project of another workspace from anywhere (Search,
Quick Access, a notification, the menu bar, a chat link, the Issues view,
`ghostex focus`) brings forward the window showing that workspace, or switches
this window to it when no window does. The VS Code view works in every window at once, all on the same
editor. The menu bar status icon, notifications, completion sounds and Keep
Awake are the app's, not each window's: Keep Awake started from any window keeps
the computer awake and shows as on in every window. The Window menu lists the
open windows (each named after its project) and Cmd+` cycles through them.
Every window open when you quit, restart or update comes back where it was at
the next launch. Closing a window while others stay open removes it for good:
its Commands panel terminals close (a remote project's Action terminal closes on
its machine too) and its Delayed Sends are cancelled (it asks first when it has
either), while agent sessions keep running. Closing the last window quits
Ghostex, and Cmd+Q quits it with all its windows.

Related settings: none; window positions and layouts are saved automatically.

### Popups (a session in a window of its own)

**Popout** (the tile at the top of a session's right-click menu, the button at the right of
the work area header, a split pane's bar menu, the Session: Popout hotkey, or
Option-click, Alt-click on Windows and Linux, on a session in the sidebar)
moves a chat or terminal session into a small window of its own; its pane shows
a card with **Show Window** and **Bring Back**. Popping out another session
adds it as a tab to the popup you used last. The popup's tabs sit in its title
bar, beside the window's own buttons (right of the traffic lights on macOS), and
show even when it holds one session; drag the title bar's empty space to move
the window. Click a tab to show it, drag it along the bar to reorder, and click its **×** (or press Cmd+W, Ctrl+W on
Windows and Linux) to send that session back to its pane. Drag a tab out of the
window to give it a popup of its own, or onto another popup to move it there;
the tab's right-click menu does the same with **Move to New Popup** and **Move
to Popup ›**, and has **Bring Back**. Drag a tab onto the left, right, top or bottom
edge of the popup's content to split it, side by side or above and below, as in
the main window (the middle shows it there instead); each split pane gets its
own tab bar, led by the name of the project its session belongs to (the title
bar then shows the session on show), and dragging a pane's tab onto another
pane's tab bar joins them again. Drag the
line between two panes to resize them, or double-click it to make them equal.
The popup's title bar has **Keep on Top** (pin,
for the whole popup; not on Wayland), **Bring Back** for the session on show
(in a split, the pane you clicked last) and **Expand** / **Shrink**. Closing the popup sends all its sessions back.
With transparency on, popups show the same glass as the main window. Popups
open again with their tabs at the next launch. Browser tabs stay in the main
window. A popup shows sessions of the project the main window is on; a session
of another project shows a card until the main window switches to its project.

Hotkey: Session: Popout (`popOutPane`) pops the focused pane's session out, or
brings it back when it is already in a popup.

## Updates (Settings > Updates)

Settings > Updates (`ghostex settings open --tab updates`, first on the Settings
icon rail, with the count in its corner) shows everything this computer uses that Ghostex
can update, as a grid of cards: Ghostex itself, your remote machines' Ghostex,
the agent CLIs you have turned on in Settings > Agents (an agent you turned off
is never checked, not even for its version), Claude Swap and
Codex Swap, Fast Computer Use (cua-driver) and SpaceO, the tools
Ghostex installed (Node, uv and the like), Hex when it is installed (when it is
missing it sits in the Not installed part, saying so when Dictate is set to use
it; Update all never installs it, and Hex installs or updates only when you
click its own button, never by itself), your extensions, the VS Code view's
code-server while that view is on, the Chromium runtime (CEF), and the Easy
Connect helper (Tailcat) that lets phones reach this computer. The helper's
card offers Update when a Ghostex update brings a newer helper than the one
Ghostex installed: Ghostex builds the new helper while Easy Connect keeps
working, then starts Easy Connect again on it once, so a connected phone
drops for a moment and reconnects on its own; pairing, approvals and which
devices are allowed in stay as they were, and if the new helper would change
this computer's Easy Connect address, or doesn't start, Ghostex keeps the
helper you had and says so on the card. It has no Update automatically, and a
helper Ghostex didn't install (your own Go or Homebrew copy, or the one a Linux
package ships, which updates with Ghostex) is shown and left alone. Each card
shows the installed and newest versions, one word for its state (Failed,
Needs you, Updating, Major), what the update does (for example "4 sessions
restart on it when idle": only chats whose agent is running now restart, a few
at a time, and the rest start on the new version the next time they start) and
an Update button; a failed update keeps its error
on the card with Retry and Dismiss, and an update Ghostex can't finish for you (an
extension asking for new permissions) says Needs you with Review…, which opens
the page where you approve it. Everything already current, and the agents
whose version Ghostex can't read, sit in
one Up to date card below. The filter at the top shows only Ghostex, Agents,
Tools or Extensions. Check now checks everything again, Ghostex included,
whatever Checking for updates says. **Release notes on GitHub** (Open GitHub)
opens https://github.com/maddada/Ghostex/releases, where every version of
Ghostex lists what changed.

**Checking for updates**, a part closed by default under Up to date (its row
shows the time when all four are the same), sets how often Ghostex checks on its
own, each with its own dropdown: Ghostex (new versions of Ghostex itself),
Agents, Tools (Claude Swap,
Codex Swap, the tools Ghostex installed, the Easy Connect helper) and
Extensions. Each is Every 15 minutes, Every 30 minutes, Every hour (the
default), Every day or Only on Check now, which never checks that kind until you
press Check now; until then the line under Updates says, for example,
"Extensions not checked yet". An item's Update automatically acts after
whichever check finds its update (`updatesCheckGhostex`, `updatesCheckAgents`,
`updatesCheckTools`, `updatesCheckExtensions`).

**Downloads.** **Download proxy**, under Checking for updates, is how Ghostex
reaches GitHub to download language files, Collab, the Easy Connect helper and
extensions. Computer's proxy variables (the default) uses `HTTPS_PROXY` (or
`ALL_PROXY`) and skips the hosts listed in `NO_PROXY`; This address sends every
one of those downloads through the **Proxy address** you type (for example
`http://127.0.0.1:3067`), even when `NO_PROXY` lists github.com; Off connects
directly. Proxy address shows only while Download proxy is This address, and
saves with its Save button or Enter. The Code editor and the Chromium runtime,
which the app downloads itself, don't use this setting. Settings keys:
`downloadProxy` (`environment`, `custom`, `off`) and `downloadProxyUrl`, for
example `ghostex settings set downloadProxy custom` then
`ghostex settings set downloadProxyUrl http://127.0.0.1:3067`.

**Pick a machine.** Once you have saved a remote machine, a Machine picker sits
at the top of the page, the same one Settings > Agents, Integrations and
Dictation use (picking a machine on one of those pages picks it on all of them
until Settings closes). The page then shows that machine's cards, Up to date
pills and Not installed part, with its Ghostex at the top; Update, Retry,
Dismiss and Update automatically run on that machine. It lists this computer
and the machines connected right now ("Only connected computers shown" at the bottom of
its list); a picked machine that disconnects goes back to this computer, and
one whose Ghostex is too old to
list its updates shows "Update Ghostex on <name> to see its updates" (update its
Ghostex from Settings > Devices, then its list appears).

**Update all machines**, beside the picker, runs every update on every
connected machine at once, each through that machine's own Ghostex. A line per
machine under the picker then says how it went: Updating 2 of 3…, Updated 3,
which item failed and why, or Skipped: not connected.

**Not installed.** Under the machine's updates, a quieter Not installed part
lists the agent CLIs, Claude Swap or Codex Swap, the tools and the Easy
Connect helper that Ghostex can install there but that aren't installed yet. Click one to install it on that
machine (point at it: "Install <name>"), the same way Settings > Agents,
Accounts or Integrations > Tools would (an agent CLI with the first install
method that works there); the pill shows a spinner while it installs, then
moves to Up to date. Nothing in Not installed ever installs by itself or
through Update all, and it is never counted in the update button. A failed
install stays in the list with its reason and Retry.

**Update all**, at the top of the updates, runs every update the shown machine
lists, each the way its own Settings row does (an agent CLI the way it was
installed, Claude Swap through uv or whatever installed it, tools through
Settings > Integrations' installer, a remote machine with its own updater).
Ghostex itself updates last and restarts once; your agents keep running. Every
agent whose CLI changed restarts into the same chat as soon as it finishes its
turn, so it runs the new version without losing the conversation (a session
you put to sleep stays asleep). Droid's updater stops running Droid sessions,
so Ghostex waits until they are idle.

**Agents from Linux's package manager.** On Linux, an agent CLI that came from
the system's package manager (pacman, apt or dnf: for example Claude Code or
Codex from Arch's or Omarchy's repositories) shows "Agent · pacman" and updates
through that package manager: Update opens the system password prompt (on
Omarchy its heading says, for example, "Ghostex: update Claude (claude-code) to
2.1.335-1"), then the package manager installs the newer package from its
repository with its own signature check. Update all asks for the password once
for all of them. Cancel, or a prompt nobody answers for two minutes, puts the
card back as it was. Ghostex offers it only when nothing else on the computer has
to change first; otherwise the card says to run a full system update (for
example `sudo pacman -Syu`) in a terminal. The prompt opens only for a click in
the Ghostex app on that computer while someone is at it (unlocked). Everywhere
else (the phone, another computer's Ghostex, Ghostex in a browser, a computer
you only reach over SSH) these rows show a lock, and Update opens a small card
with the agent, its old and new version and one password field. Type the
password of the computer the agent is on and press Update. It goes straight to
sudo there for this one update: Ghostex doesn't save it, log it or show it in a
chat or terminal, and sudo doesn't remember it. The card then shows the progress
and the result, with Show details for the package manager's output; after a
wrong password you can try again. Closing it while it updates doesn't stop the
update, and a notice says when it ends. Update all asks once per computer for
all of its password updates. When the update is done, **Set it up** next to "Want
one-click updates next time?" switches the agent so it stops asking (see below). A
computer with an older Ghostex, or whose sudo takes a password only in a
terminal, opens a terminal that asks for it instead. The same runs from a
terminal: `ghostex agent-cli update claude`, or `ghostex shown-command open
agentSystemUpdate:claude,codex`. These agents have no Update automatically.

To stop needing the password, press **Switch, no more passwords** on the
agent's card in Settings > Updates or Settings > Agents. After you confirm,
Ghostex installs the agent with its own official installer in your home folder
(no password), then opens a terminal that removes the package manager's copy
(`sudo pacman -R`, your password one last time). From then on Update runs with
one click, and the system update no longer updates that agent. If you close the
terminal before the removal, the new copy stays in use and Settings > Agents
says the old copy is still installed, with a Remove button. From a terminal:
`ghostex agent-cli switch-install claude`.

A version that is really a build id (the VS Code view's code-server) shows no
number on its pill; point at the pill to see it whole.

Each card has an **Update automatically** switch, off by default: Ghostex then
installs that item's updates by itself, only while it isn't in use (an agent
while none of its sessions is working, the other tools while no agent is
working). On Ghostex's own card, and on a remote machine's, it is that
machine's Keep this machine up to date.

The **update button** (a down arrow) in the chat's top bar, left of the
project name, shows how many updates need you: Ghostex, the agents you use,
Claude Swap, Codex Swap, Fast Computer Use and SpaceO when installed, the VS
Code view when it is on, the Chromium runtime, and anything whose update
failed. Click it for a short list with **Update all** and **Open Updates…**;
other updates (tools, extensions, remote machines) are counted only on the
page. The count includes every connected computer's updates; an item from
another computer names it ("Claude Code · Linux box"). Agent and tool updates
alone show the arrow and the count in grey. When a new Ghostex release is
waiting on this computer, the arrow turns full colour with a small dot in your
theme's accent colour, and the count beside it is the other updates; on
Windows and with the AppImage, once the release has downloaded, the arrow
becomes a restart arrow with the same dot. Point at the button to see what is
waiting. Click an item in the list to update it (or Retry a failed one); the
list stays open and the item shows a spinner while it updates, and the update
button shows a spinner while any update runs. When an update fails the button turns red and stays red until you
dismiss the failure: the item shows a red icon (point at it to see why it
failed) and an × that dismisses it. Dismiss on the item's card in Settings >
Updates does the same; a dismissed failure stays hidden in every window until
that item's next update. An item only the page can finish (Needs you) opens
Settings > Updates.

### Go back to the version you had

When Ghostex updates itself it keeps the version you had, so you can go back if
something isn't working right. Settings > Updates > **Go back** shows "Go back to
11.7.1" (the version before this one): press Go back… and then Go back, and
Ghostex closes and opens again on that version. Your chats, projects and
settings stay as they are, and Ghostex doesn't offer the version you left again
until a newer one is out. If a new version closes unexpectedly twice in its
first day, the next time you open Ghostex it says so before any window opens and
offers Try again or Go back. On Linux, a deb or rpm install shows the one command
that installs the older version (Copy command); with no kept copy, Download opens
that version on GitHub. Every older version is also on
https://github.com/maddada/Ghostex/releases (Older versions, Open GitHub). A
release that changes your data in a way the version before can't read doesn't
offer Go back.

## Experience (Settings > Experience: Chill, Regular, Advanced)

Experience sets how much the chat box, chat, sidebar and Settings show, on the
computer and on the phone, each device on its own. Chill is a minimal chat box
(the field, the model, the effort, •••, the mic and Send),
one-line status while agents work (in Quiet View the running turn stays one line
that counts its time, "Working · 1m 12s", and each line names only its reports),
and a clean sidebar with names only. Regular is the balanced default: it adds
Maximize chat box on the computer, live tool calls in the
newest turn, and full sidebar icons without extra clutter. Advanced gives full
control: everything in Regular, plus last-active times on sessions, all Power
User Flags in Settings on the computer, and the context ring in the chat box on
the phone. The sessions list uses the Sidebar's presets (Chill is Minimal,
Regular is Recommended, Advanced is Detailed).
On the computer the page opens with a small preview of Ghostex (the sessions
list, a chat and its chat box). Click Chill, Regular or Advanced for the whole
app, or a level for one area (Chat box, Chat, Sessions list), and the preview
shows what changes: parts that come in light up, parts that go away are
outlined and fold out. Nothing is saved until you press Apply; Cancel puts your
settings back. Each area says in plain words what its level shows, with a chip
for every part (struck through when it is off), and pointing at an area lights
it in the preview. Custom on an area opens the exact switches its levels set,
right there; flipping one is tried on the preview too, and an area whose
switches match no level says Custom. Every switch also stays on its own
Settings page.
On the computer, the level you pick for the whole app is saved (`experienceLevel`).
Advanced also shows every Settings page's Power User Flags, the rarely needed rows
each page keeps together in a collapsed section at its bottom. Chill or Regular hide
them again, except on a page where one of them differs from its default, so you never
lose a setting you changed. Settings search finds a flag only while its page shows it.
Picking levels one area at a time (Chat box, Chat, Sessions list) saves the level too
once all three areas are on the same one.
While the whole app is on Regular, a Native chat offers no **Switch to Terminal-based**
(not in its `•••` menu, not on its cards, not by shortcut); a Terminal-based chat
still offers **Switch to Native**. Chill, Advanced and Custom offer both.
While the terminal button is off the chat box, the ••• button turns red when
the terminal has a problem, and pointing at it says why. A new phone asks once after pairing,
with Regular picked. Settings keys: `chatComposerTerminalButton`, `chatComposerContextRing`, `chatComposerMaximize`,
`chatQuietViewCalm`, plus the Quiet View and Card details keys; open the page
with `ghostex settings open --tab experience`.

## Language (Settings > Experience > Language)

Ghostex's own words can show in English, Bahasa Indonesia, Русский (Russian),
简体中文 (Chinese, Simplified), 日本語 (Japanese), Français, Deutsch, Português
(Brasil), Español, Polski or Türkçe. Pick one in the Language row, the first row
of Settings > Experience; the computer and the browser build switch at once.
The phone has its own Language row at the top of its Settings > Experience.
Ghostex starts in English on every computer and phone, whatever the system's
language, until you pick one, and it never asks. What is translated: Settings
(its pages, rows, explanations, buttons and search), the dialogs, the
sidebar's menus, tooltips and the menu bar on the computer, and the phone's
Settings and its shared screens. Chats, what agents write, and names of
projects, sessions and files stay as they are; anything not translated yet
shows in English. Settings search finds rows by their English words too.
Settings key: `language` (`en`, `id`, `ru`, `zh-CN`, `ja`, `fr`, `de`,
`pt-BR`, `es`, `pl`, `tr`; default `en`), for example
`ghostex settings set language de`.

English is built in; every other language downloads when you pick it (about
150 to 200 KB, one file per language), so the app download carries none of
them. A status line under the Language row says "Downloading Deutsch (170
KB)…" until it arrives and the words switch. Offline or failed, a card under
the row says "Couldn't download Deutsch, so Ghostex stays in English." and why:
the computer couldn't reach the download server (no connection, or a proxy
setting such as `NO_PROXY` listing github.com sends it around the proxy), the
network blocked it (a firewall or proxy), the server answered with an error, or
the file that arrived didn't match the release's fingerprint. Try again
downloads it again, Details shows the raw error, and it tries again at the next
start too. Behind a proxy, set **Download proxy** in Settings > Updates >
Downloads (below): a failed language file downloads again as soon as you change
it. gxserver keeps the proxy variables it started with, so after changing
`HTTPS_PROXY` or `NO_PROXY` themselves restart it (`ghostex server restart`)
before Try again. The computer's files come from Ghostex's
components repository, checked against the size, fingerprint and Ghostex
signature sealed into the release (like the Code editor and Collab); the
phone's come from its update server and are checked against the fingerprint in
its signed update. After an app update, a language whose words changed
downloads again in the background at the first start while the old file stays
in use; nothing downloads when nothing changed, and old files are removed. The
CLI and the browser build use the same download.

## Appearance and app

Reset all settings to defaults (Settings > About) puts every setting and the app
icon back to their defaults, except the remote machines you added, the usage analytics
switch and What Ghostex reads (Settings > Accounts). It asks first, in a "Reset all settings?" dialog
that needs a second click (from 11.6.0; before, one click reset everything with no
way back). While a Settings confirmation such as this one, Turn on Skip permissions? or
Install Hex? is open, the keys you type stay in it instead of going into the
Settings search behind it.

Settings shows only the rows that apply: a setting that only matters while its
parent switch is on is hidden while that switch is off, and comes back when you
turn the switch on (for example Background opacity under Terminal Transparency,
Continue on Opus under Switch accounts, or Autopilot's rows while Autopilot
is off). An agent you turned off in Settings > Agents keeps only its switch,
its command line group, Duplicate and Delete; its other rows come back when you
turn it on. This is the same on the computer, in the browser and on the phone.

Ghostex is free and open source. The second time you open the app, a small
card in the sidebar asks for a star on GitHub: **Star on GitHub** opens
Ghostex's GitHub page in your browser, and **Dismiss** puts the card away for
good. Once you have starred, a later day may bring one more card asking whether
you'd like to tell people about Ghostex on X (**Post on X** or Dismiss); it
never comes back after that. Settings > About always has a **Star on GitHub**
row.

Any agent can restyle Ghostex when you ask it ("make it darker", "give it a blue theme",
"let more of my desktop show through"). It changes the settings on the Interface pages with
`ghostex theme set`, several at once as one change, and they apply at once, as a change in
Settings does. The agent's chat shows a Theme changed card naming the agent and listing what
changed, with Undo. When a change makes something hard to read (a sidebar or work area tint so
low that text sits on the desktop, an outline colour that barely shows), it is still saved, and
the card and the command say what is hard to read. `ghostex theme undo` and `ghostex theme redo`
step through the last 20 changes, kept across restarts, and `ghostex theme history` lists them
with when they were made, by which agent or by you, and what changed; Undo is refused once a
setting it would put back was changed again.
Ghostex keeps two complete looks, the **Dark setup** and the **Light setup**: each has its own
colour, Colourfulness, theme, artwork and its Dimming, Blur, Style and Black and white, Animated
background with its Speed and Brightness, Transparency (on or off) with its Strength, tints, Blur
and Menu blur, terminal palette and background, theme colours and active pane outline colour.
Fonts, sizes and text strength are shared. **Ghostex uses**, the line at the top of Settings >
Themes, picks which one the app shows: **Dark**, **Light** or **Auto** (follows your computer's
light or dark mode; `sidebarTheme` `dark-2`, `plain-light` or `system`). With Dark or Light the
Themes page is that setup only, titled Dark setup or Light setup. With Auto it opens on the setup
your computer wants and a round sun or moon button by the title flips to the other one; while you
edit the setup your computer is not using, Ghostex shows it live, and goes back when you flip back
or leave Themes. Someone who had Ghostex before the two setups sees nothing change: the settings
that were one for both (Colourfulness, the artwork's controls, the Animated background's speed and
brightness, the blurs and the outline colour) are copied into both setups once, and Transparency's
Dark only and Always become off or on in each. The light setup's copies are the same settings with
`Light` at the end (`windowArtDimLight`, `windowGlassBlurRadiusLight`,
`workspaceActivePaneBorderColorLight` and so on), and `windowGlass` gains `lightOnly`.
Settings > Themes shows this in the Themes group, under Ghostex uses, in three tabs: **Built-in**
(Ghostex's own themes), **Community** (themes people made and shared) and **Your themes** (looks you
saved). Built-in and Community list only the setup's own themes (dark themes in the Dark setup,
light themes in the Light setup), four cards a page, with the tabs, search and the arrows with
"1 / 4" to turn the page on one line; it opens on the page with the applied theme, and a new search
starts at page 1. A card shows the theme's picture and name, and **Applied** on the one that setup
uses. One click on a card applies it. Before the first one, Ghostex keeps the look you have, all of
it, and while you try themes a bar under the cards says **Trying <theme>** and "Your look, <its
name>, is kept until you choose.", with **Go back** (puts your look back) and **Keep <theme>**;
trying more themes never replaces the kept look, saving the look under Your themes settles it too,
and nothing shows once you have settled. The Built-in themes start with
**Default**, Ghostex's own look (it puts the shipped colours, glass and Animated background back),
then the eight **Art** themes, Ghostex's main themes: Orchid (Orchid Dusk, muted plum with dusty
rose accents over a dusk orchid artwork drawn in dither dots), Moonwater (a quiet mountain night in ink and
silver), Polar (Polar Night, a frozen sea of pack ice under a faint aurora, in cold graphite with
ice-white text and an aurora green accent), Glasshouse (a Victorian conservatory in evening mist,
in near-black evergreen with a muted sage accent), Red Earth (sculpted dunes in soft clay and dusty rose), Deep
Current (luminous ocean currents), Night Garden (wildflowers in a plum dusk) and Nocturne Canyon
(a desert under a hazy moon). An art theme paints its artwork behind the sidebar and the work
area and keeps the window solid, so your desktop never shows through; its colours, text, grey
text and accent come from the artwork. Then four **Light** art themes: Tide (Morning Tide, a misty
coastline in sea glass blue and sand), Sage (Sage Hill, soft meadows in sage and cream), Lilac
(Lilac Hour, hills over a still lake at first light) and Paper (Rice Paper, an ink wash landscape
on warm paper with a cinnabar accent); applying one sets the Light setup's colours and artwork,
leaving the Dark setup as it was. Then come four **Agent-made** looks
(Firefly, Ember, Synthwave and Inkstone: Firefly Forest, Ember Forge, Synthwave '84 and
Inkstone). Every card shows a little Ghostex window drawn in that theme's colours, over its artwork when it has one.
**Community themes** come from the Ghostex extensions repository on GitHub, each credited to its
author ("by Cagatay Ünlü"): Catppuccin Mocha, Latte, Macchiato and Frappé, Tokyo Night (Night,
Storm, Moon and Day), Solarized Dark and Light, and Nord to start with, each with its picture, its
artwork and a matching terminal palette (a card also says where its colours come from, such as
the Catppuccin project). The list loads from GitHub when you open the tab, so a newly accepted
theme shows up without a Ghostex update; offline you see the list as it last loaded. Clicking one
downloads the theme, checks it and applies it as one theme change. A community theme can only set colours and a few look choices of the Themes
page (never a font, a size, a file on your computer or anything outside Themes), and a dark
theme leaves light mode alone. Its artwork is kept as this computer's **Your image** picture, so
Artwork below shows Your image picked, and like any Your image picture it stays on this computer
when settings sync. To share one of yours, save it under Your themes, open its ⋯ menu and choose
**Submit to Community themes…**: give it a name, your name as the card should show it and one
line about it, and Ghostex opens a filled-in "Community theme" issue in the Ghostex extensions
repository on GitHub with the theme's values. Ghostex copies a picture of your window when it
can: paste it into the issue's Screenshot box (or add one yourself) and press Create; the screenshot only lets the reviewer
see it, and once the theme is accepted it appears under Community themes for everyone. From a
terminal: `ghostex theme community` lists them, `ghostex theme community apply <theme>` applies
one, and `ghostex theme submit "<saved theme>" --name <name> --author <you>` prints the link.
The phone's Settings > Themes has the same three tabs (Community themes once a computer is
connected; the phone keeps its own Your themes, with Rename, Update to current look and Delete),
tap a card to apply it to the phone's own look, with the same trial bar (Go back and Keep) as on
the computer; a community theme's artwork doesn't show on the phone. Its Design a theme card asks
Ghostex AI on the connected computer, and **Use <computer>'s look** brings the result to the phone.
A theme starts with its own backdrop: its still artwork for Default, every Art theme and every Agent-made look
(you can still switch any of them to Animated in Artwork below). **Your themes**, the third tab, keeps
looks you save: the **Save this look** card, first while the look on screen isn't saved, names it
(its colours, artwork and transparency) and adds it as a card showing a small Ghostex window in its
colours, with its artwork behind; clicking one switches to it (the trial bar's Go back puts your
look back), and the ⋯ on its picture opens **Rename**, **Update to current look**, **Submit to
Community themes…** and **Delete**. Saved themes sync with Appearance (`savedThemes`). **Artwork**,
its own card under the themes, is what is painted behind the sidebar and the work area in the
setup on show, with any theme, in one row of tiles with arrows and "1 / 3" in its header: None,
every theme's artwork, **Your
image…** (any picture you choose; Ghostex keeps a copy on this computer, and it stays on this
computer when settings sync) and **Animated** (a calm animation in your theme's colours, or your
own video, behind the glass), with Animated's previews and controls (Strength, Speed, Brightness,
and Play only when plugged in; or Strength, Blur, Video position and Play only when plugged in for
Your video) right under the row while it is picked. No artwork
ships inside Ghostex: each downloads from GitHub the first time it shows (0.2 to 0.5 MB) and is
kept, so it shows at once after that. A theme applies its colours at once and its artwork fades
in when it arrives; offline the window stays solid in the theme's colour until it can download.
Light themes paint their artwork in light mode too. While an artwork or Your image shows, the
window is solid and **Strength** (how much of it shows through the sidebar and the work area),
**Style** (how the artwork is drawn: **Picture**, the default, as the picture itself; **ASCII**, as
characters over a soft blurred copy of it, or **Dither**, as halftone dots, both rising from the
bottom of the window and fading out toward the top, with a chat's text on a soft panel of the
theme's colour; `windowArtStyle`), **Black and white** (off by default; on draws ASCII or Dither in
the theme's own text colour and a Picture in greys; `windowArtMonochrome`), **Dimming** and **Blur** sit right under the row; Window transparency, under Customize this look, then says
transparency is paused, with **Use transparency** to take the artwork off. Clicking a tile sets the whole look as one theme change, the same as
`ghostex theme apply <theme> [--background art|live|transparent|solid]` (`ghostex theme list` lists them in the row's order, with their backgrounds; `ghostex theme background list` and `ghostex theme background set <image|art|live|transparent|solid>` pick a background); the trial bar then names it (`ghostex theme undo`
undoes it from a terminal). Hovering a look shows **Make it your own**, which opens a Help chat
with the prompt that describes it as the draft, to change and send. **Design any theme with AI**,
the card at the top of Themes, has **Design a theme**: it opens Ghostex AI's chat with a guided
custom-theme flow (`ghostex chief design-theme` from a terminal). It asks what mood, colours and
artwork you want, has the artwork made by the agent you have (Codex when a Codex account is added
in Settings > Accounts, else Gemini when Antigravity is signed in on this computer, else Ghostex AI
draws it in code; the card says which, as `ghostex chief theme-artist` does), applies it with
`ghostex theme background image <path>` together with matching theme colours, and offers to tweak
it, save it to **Your themes** (`ghostex theme save <name>`) or submit it to Community themes. In
Settings a theme fills the setup on show and never changes Ghostex uses; from a terminal,
`ghostex theme apply` still switches an app showing light mode to Dark for a dark theme. No theme
changes your fonts. The looks share Inkstone's calm way:
a deep, muted colour, paper-white text, a muted accent, faint borders and an Animated
background, each in its own hue. Out of the box Ghostex uses Dark with the Aurora Fjord
artwork, the custom colour #404e78 and a sky-blue accent, and light mode has the Hillside Farm
artwork on a warm cream (#fcf3da); a computer that already had Ghostex set up keeps the look it had.
Under the themes and Artwork, **Customize this look** folds the rest into one card of rows:
**Colours**, **Window transparency**, **Chat colours** and **Terminal
colours**, each with a summary of what it is set to ("Midnight, soft", "Paused while artwork is
on"); click one to open it in place. They start closed each time the app starts and stay as you
leave them until you quit, and a Settings search opens the ones that match.
Theme colours go further than the colour squares: borders, dividers, text, grey text, the
accent, links, cards, controls, menus, the selected and hovered rows, the focus ring, your
messages, the chat box, code blocks and the success, warning and danger colours, each set apart
for dark and light mode. A colour is an opacity of the text colour over what is under it (4%),
which stays see-through on window glass, or a colour (#7dd3fc, or #7dd3fc80 with its opacity);
one not set keeps the theme's own. Links follow the accent while Links is empty, and the chat's
pill dots take the accent (questions), warning (working) and danger (approvals) once those are
set. Agents set them with `ghostex theme set` ("the borders are too bright" becomes
`ghostex theme set --dark border=4%`), and you can in Settings > Themes. **Chat colours** has Chat theme and a live chat preview.
**Fine-tune colours**, in Power User Flags at the bottom of the page (shown on Experience > Advanced, or once one is changed), has every colour under More theme colours: Your messages, Chat box, Cards and Accent first
(Your messages' slider says how see-through your bubble is, so the glass shows through it), then Borders, Dividers,
Text, Grey text and the others. It is closed each time the app starts; opened or closed, it stays that
way until you quit, and its summary says how many of them are set. Every colour
has a swatch that opens the colour picker, a box for an exact value, an opacity slider once it is
set and Reset, with one line per appearance the app shows. The **Floating Editor** button by the
setup's title changes them in a small window over the app, so you see every change live. They change the
computer's own window and the web app; the phone keeps its own look. When a colour makes text hard
to read (under 4.5:1 for text, 3:1 for grey text, the accent, links and status colours, the text
on a fill) or a border or divider all but vanish, the change is saved and the card says so.
Commands: `ghostex theme list`, `ghostex theme apply <theme> [--background ...]`, `ghostex theme background list|set|image`, `ghostex theme read`, `ghostex theme set <key>=<value> ...`, `ghostex theme save <name>`, `ghostex theme undo`, `ghostex theme redo`, `ghostex theme history`, `ghostex chief design-theme`. Settings: `themeRoles`, `windowArt`, `windowArtLight`, `windowArtDim`, `windowArtBlur`, `windowArtImage`, `windowArtImageLight`, `savedThemes`.

Settings has an **Interface** group in its sidebar, right under Experience, with seven pages: these four for the look,
then Sidebar, Sessions and Broadcast Mode (`ghostex settings open --tab interface` lists the four look pages' settings):
**Themes** (`--tab theme`): the Design any theme with AI card, Ghostex uses, the setup's themes (Built-in, Community and Your themes; the **Floating Editor** button by its title closes Settings and opens a compact draggable floating window over the app so you see every change live), Artwork, then Customize this look's folded Colours,
Window transparency, Chat colours (with Chat theme) and Terminal colours (Terminal theme,
the palettes, Terminal background and its colour, Terminal background opacity, and the
background image); **Text & Fonts** (`--tab textFonts`): Fonts, Terminal text (the terminal's
font weight, bold text, line height and letter spacing) and Text; **Size & Zoom** (`--tab
sizeZoom`): Size (Scale and More size options); **Window & Layout** (`--tab windowLayout`, listed only with Experience on Advanced or one of its rows changed, since all its rows are Power User Flags, or while a search finds Close buttons): Window frame
(Close buttons, Scrollbars), Panes (the active pane
outline) and Panels (Animations, Commands pane side). Each page keeps its rarely needed rows
in Power User Flags at its bottom, shown on Experience > Advanced: Menu blur, Fine-tune colours and the
terminal background's image and opacity on Themes; Text strength, Show thinking in grey and the
Terminal text rows on Text & Fonts; the sidebar's width and the Commands pane's height on
double-click on Size & Zoom; and every row of Window & Layout, with Fold speed (how fast sidebar
sections fold, which Animations also sets) and Close side panel with its last tab. Each setting is on one page, and these pages link nowhere else. A search for a row inside a More
fold opens it.
Fonts: App font lists the fonts installed on this computer, with a search field and
each name drawn in its own font; monospaced fonts sit at the end of the list. The
pick applies to the whole app (sidebar, chat, composer, menus, dialogs, Settings,
tooltips and notifications), while terminals, code, diffs and other monospace text
keep their own font. App default, at the top of the list, goes back to Ghostex's
own fonts. A saved font that isn't on this computer stays listed as not installed,
and the app uses its own fonts until it is. The phone keeps its own font. To make
chat text stronger, use Settings > Text & Fonts > Power User Flags > Text strength, from the standard colour
(0%, the default) up to full white in dark mode or full black in light mode, on the
computer and the phone; muted text, links, code blocks and status colours stay as they are.
Settings: `sessionChatFontFamily`, `terminalFontFamily`, `sessionChatTextStrengthPercent`.
Size & Zoom sets how big things are. Scale (70% to 200%, 100% by
default) sizes the sidebar, every chat, files open in Files (with the Changes diff)
and the terminal text together; the header, tabs, menus and dialogs keep their size.
Cmd+= and Cmd+- (Ctrl on Windows and Linux) step Scale from anywhere except a web
page, which keeps its own zoom, and Cmd+0 sets 100%. Turn on Scale areas separately
(under More size options, which opens by itself while it is on) to give each area its own slider instead: Sidebar zoom (50% to 200%), Chat zoom and
Files zoom (70% to 200%) and Terminal font size (8 to 32 points). Each starts at the
size Scale gave it, Scale no longer applies, and the keys change only the area you
are in (in a terminal, only that terminal until it restarts). If you had changed one
of those sizes before UI Scale existed, the switch starts on, so nothing
changes size. The Terminal page's Font size row links here.
On Linux, the whole app first takes its size from your desktop's display scale
(GNOME, KDE, Hyprland and COSMIC included), so the header, menus, dialogs and web
pages match your other apps, and UI Scale applies on top. Display scale,
last under More size options (Linux only), shows the scale Ghostex found and lets
you pick a fixed one from 100% to 300% if it gets it wrong; a fixed one takes
effect when Ghostex restarts. On Automatic, Ghostex follows a scale change while it
runs: a new primary screen or a changed scale on GNOME, KDE, COSMIC and Xfce, and on
Hyprland the scale of the screen its window moves to. Web pages keep the scale they
started with until Ghostex restarts, unless Draw web pages in the window is on. The first time Ghostex finds a display scale above 100% on
COSMIC while UI Scale is raised, it offers once to set UI Scale back
to 100%.
Settings: `interfaceScalePercent`, `interfaceScaleAreasSeparately`, `linuxDisplayScale`, `agentManagerZoomPercent`, `sessionChatZoomPercent`, `filesZoomPercent`, `terminalFontSize`.
Colours: **Ghostex uses**, at the top of Themes, picks Dark (the default), Light or Auto
(follows the operating system appearance); Dark mode colour and Light
mode colour, each a row of sixteen small colour squares (Graphite, Black in dark mode or White in light mode, Slate, Midnight, a deep navy, Blue,
Indigo, Teal, Green, Forest, Olive, Amber, Orange, Red, Rose, Pink and Purple;
picking a dark colour gives light mode the same colour while light mode still has
the matching colour and you have not picked one there yourself, and the light row
says when it still follows) and a + square for a
custom colour (the default in both: #404e78, a deep blue, in dark mode and #fcf3da, a warm cream, in light mode), which opens a colour picker (with HEX, R, G and B boxes) right at
the square; and Colourfulness, a fine-grained slider from Subtle to Full (Soft is the default;
the name of the nearest of Subtle, Soft, Balanced, Rich, Vivid and Full shows beside it)
that sets how much of the colour shows in the sidebar and work area at once, with a small
sidebar and work area preview. Past Vivid, the colour fades toward the colour you picked
itself and is exactly that colour at Full, so a flat theme such as Monokai Pro Machine
(#273136) can colour the whole window; in dark mode a colour too light for the
sidebar's text is deepened just enough to stay readable, and in light mode a colour too
dark for the dark text is lightened just enough. Colourfulness also sets how deep a custom colour
is; it has no control of its own. More colour options can set the sidebar and
work area colourfulness separately; the active pane outline and its colour are on
Window & Layout, under Panes.
Picking a colour square never overwrites the custom values, so picking the + square again
restores them (a theme does set them).
The work area is always drawn as a card inside the window: a thin margin all around it and a
hairline border, framed with the sidebar hidden and in full screen, with web pages in it following
the card's rounded corners. There is no other layout to pick. The sidebar is at least 196pt wide.
Close buttons: Left / Right (macOS, Left by default) says where the X that closes a dialog or a pop-up message sits. Left is the top left, where macOS puts a window's close button: the corner X of every dialog and of the dialogs inside Settings, the X in the header of the Markdown table, Mermaid diagram and page windows and of the picture viewer, and the X of the messages that pop up at the bottom of the window (`closeButtonsOnRight`). It is a Power User Flag: search Settings for "close buttons" to find it at any Experience level, or pick Advanced in Settings > Experience to list its page, Window & Layout. On Windows and Linux the X stays at the top right.
Scrollbars: System / Always / While scrolling (Window & Layout > Window frame, System by default) says when the scrollbars of the chat, Settings, the sidebar's session list, Quick Access, the Beads view and terminals show. System follows the computer: they stay on screen when Windows' "Always show scrollbars" is on, macOS's "Show scroll bars" is set to Always, or GNOME's overlay scrolling is off, and otherwise show only while you scroll or point at them. Always keeps them on screen everywhere; While scrolling shows them while a list moves or the pointer is on them. A change in the computer's setting applies without a restart. Each bar is a thin line that widens when the pointer comes near, so it is easy to grab (`scrollbars`). A terminal's own Scrollbar setting (Terminal > Behavior: System or Never) still hides its bar with Never; System follows this row (`terminalScrollbar`).
The chosen theme colors the
sidebar and window chrome, the sidebar's dropdown menus, and the chat view
background (chat keeps following its own Chat theme setting, so a light chat in a
dark app uses the light theme's color). Chat and terminal: Chat theme and
Terminal theme default to Follow app, with optional Light, Dark, or System
overrides; its Terminal palettes row holds the terminal palettes. Existing
saved themes are preserved, and a saved dark contrast or tint that differs from
the default starts on the custom colour. The accent color (status highlights,
accent text, advanced-setting markers) is Accent under Fine-tune colours; while that is
empty it follows the dark theme's tint hue, and a neutral tint keeps the sky-blue accent.

On the phone, **Colours** has Appearance (System, Light, Dark), Dark mode colour, Light mode
colour and Colourfulness from Subtle to Full; **Set the sidebar and work area
separately** gives each its own slider, and a custom colour uses a hex field.
**Chat theme** and **Terminal theme** can Follow app, System, Light or Dark
independently. **Terminal palette in dark mode** and **Terminal palette in
light mode** open searchable lists. **Settings > Terminal > Terminal
background** chooses Black / white, Follow theme or Custom color.

On the phone, **Settings > Themes > Import Ghostty theme** opens a local
file to add a private terminal palette, not an app theme. The file needs
background and foreground colours and all sixteen palette entries, using
six-digit RGB hex colours; other Ghostty settings are not imported. After
**Palette imported**, choose it in Terminal palette in dark mode or Terminal
palette in light mode: importing does not select it or replace your current
colours. An unreadable or invalid file says why and leaves the palettes as they
were.

Window glass lets the blurred desktop show through the sidebar, the work area,
terminals, and chat on macOS, Windows and Linux. On macOS and Windows, menus and most dialogs (Rename
Session, Quick Access and the like) turn frosted to match. The Transparency group edits the setup on show (Dark setup or Light
setup): its Transparency control is Off or On for that setup. Out of the box both setups show artwork,
which keeps the window solid; with the artwork off, transparency is on in both on macOS and Linux
and off in both on Windows (`windowGlass` keeps `auto` for dark only, `frosted` for both, `opaque`
for neither and `lightOnly` for light only). Strength sets how see-through that setup is, from 0
(fully solid) to 100 (fully clear); the default is 45, where dark mode's work area is tinted a
little more than the sidebar. The setup's two tint
settings under More transparency options set them apart by hand; moving
Strength afterwards moves both and keeps that difference (it narrows only where a tint reaches 0
or 100). Blur sets how soft what shows behind the window looks, from 0 (sharp) to 100 points;
the default is 4, and each setup has its own (`windowGlassBlurRadiusLight`). On Windows, Fully transparent uses Windows' own blur, which has no amount
to set, so there Blur is a choice instead: Acrylic (the default, Windows' frosted blur, which stays
blurred while Ghostex is in the background), Plain blur (the same blur without Windows' grey
frost, so Strength can go fully clear; it takes more work to draw) or Off (what is behind shows
sharp; the fastest) (`windowGlassWindowsBlur`). The Blur slider shows on Windows once Show
behind is Wallpaper or the background is Animated, where it softens the wallpaper, picture
and video (`windowGlassBlurRadius`).
On macOS, Menu blur (in the Themes page's Power User Flags) does the same for menus, panels, dialogs
and tooltips: menus, panels and dialogs blur a quarter more than the number (21.25 at the default
17) and tooltips use it as is (default 17; menus opened after the change use it; macOS only;
each setup has its own) (`windowGlassMenuBlurRadius`, `windowGlassMenuBlurRadiusLight`). Show
behind sits in the Window transparency card; More transparency options holds the wallpaper
position and the sidebar and work area tints.
Files, Beads, the browser, and the code editor stay opaque. Turning on Reduce
transparency in the macOS accessibility settings, or turning off Transparency effects
in Windows Settings > Personalization > Colors, always makes the window opaque. Turning
transparency on or off, or changing any of its choices, applies to every open Ghostex
window at once, without restarting. On Windows the corners of menus and pop-ups follow
Windows' own rounding.
Show behind (on macOS, Windows and Linux) is two small tiles: Fully transparent shows everything behind Ghostex; on macOS, in full screen (where nothing sits behind the window) it shows your desktop wallpaper blurred and tinted the same way, and leaving full screen shows everything behind Ghostex again (a solid color wallpaper stays black in full screen). Wallpaper shows just your desktop wallpaper, so other windows never show through; built-in wallpapers such as Sequoia show as a still picture of that wallpaper, and a solid color wallpaper shows everything behind the window. A picture chosen for the glass before Settings offered Your image keeps showing (Show behind says so; pick a tile to switch). Animated (picked as the last tile of Artwork) shows something moving behind the glass, the same on every platform, chosen for dark mode (Aurora at first) and for light mode (Ink at first): one of eight calm animations drawn in your theme's colours (Aurora, Ink, Drift, Nebula, Silk, Bokeh, Waves, Mesh), so switching themes or Colourfulness recolours it at once, or, on macOS and Linux, Your video, a .mov, .mp4 or .m4v file you choose, which plays muted, looping and blurred (a mode set to Your video with no file shows everything behind the window). On Windows, Animated pauses when Show animations is off in Windows Settings > Accessibility > Visual effects (showing a still frame) and in battery saver. Its controls sit directly under its previews: Strength sets how much of it shows through the sidebar and the work area, Speed sets how fast the animation moves (a quarter of its pace to twice as fast; 1 by default) and Brightness how bright it glows (50% by default; every animation is about as bright as the others at the same setting); your own video plays as it is (with Blur and Video position under it). An animation loops every two minutes without a seam, and changing the animation, theme or brightness, or switching between an animation and your video, fades rather than jumping. Nothing is downloaded. Animated pauses whenever Ghostex is in the background, hidden or minimized, while the display sleeps and in Low Power Mode; Reduce Motion shows a still frame; and Play only when plugged in (on by default) pauses it on battery. For Wallpaper, Picture and Your video, Picture position picks Moves with the window (the picture covers the window and moves with it) or Stays with the desktop (the default: the picture stays put while the window moves over it, and can trail the window while you drag it) (`windowGlassSource`, `windowGlassImagePlacement`, `windowGlassImageDark`, `windowGlassImageLight`, `windowGlassLiveStyleDark`, `windowGlassLiveStyleLight`, `windowGlassVideoDark`, `windowGlassVideoLight`, `windowGlassLiveSpeed`, `windowGlassLiveBrightness`, `windowGlassVideoOnlyOnPower`).
On Linux, transparency works on Xorg and Wayland desktops (the desktop app currently uses XWayland for its embedded pages). Fully transparent uses your compositor's blur: on Hyprland, keep background blur enabled; on Xorg, run a compositor with transparency and blur support. The compositor controls the blur's strength. Where the desktop does not blur windows (Hyprland with blur off, which is Omarchy's default, and GNOME), Ghostex keeps the window solid instead of showing what is behind it sharp, and the Transparency row's info says so; on Omarchy, turn on Glassy Windows (Omarchy menu > Appearance > Windows > Window Opacity) and the glass comes back at once. Wallpaper and Animated backgrounds work without compositor blur. Wallpaper reads the picture reported by Hyprpaper, swww/awww, GNOME, Cinnamon, MATE or a single-screen Plasma desktop; when no readable picture is available it shows Fully transparent. Stays with the desktop works on X11 and Hyprland; other native Wayland compositors cannot report the position needed for this mode, so use Moves with the window. Your video requires FFmpeg (included as a Linux package dependency). Animated respects battery power, the power-saver profile, and disabled desktop animations (`windowGlass`, `windowGlassSource`, `windowGlassImagePlacement`, `windowGlassVideoOnlyOnPower`).
While glass is on, four sliders tune it, each in dark mode and in light mode: Sidebar tint and Work area tint set how much of the desktop each area hides, independently, so either can be the darker one; lower shows more of your desktop.
Always keep this computer awake (Settings > Power & Sleep > Power, on by default on macOS,
Windows and Linux) stops the computer from going to sleep by itself while Ghostex is open, even
with no session running, so your phone and other computers can always reach it. The screen still
turns off and locks as usual, closing a laptop's lid still puts it to sleep, and you can still
put it to sleep yourself. A laptop on battery stays awake too, which uses more battery; turn the
switch off if you do not want that. Keep the screen from locking (off by default, same place)
also keeps the screen on and stops it from locking by itself; it never unlocks a screen that is
already locked, changes none of your system's own lock settings, and you can still lock it
yourself. On Sway the screen still locks. Both end when Ghostex quits (`keepAwakeAlways`,
`keepAwakeScreenUnlocked`).
On macOS, Keep Awake in the sidebar's menu keeps the computer and its screen on for a chosen
time, and Don't Keep Awake there also lets go of the two switches above until Ghostex restarts,
you change one of them, or you start Keep Awake again.
For Remote screen with the lid closed, enable Prevent lid-close sleep in
Settings > Power & Sleep > Power User Flags and start Keep Awake before closing the lid.
Approve the helper installation on the Mac if prompted. With Remote screen
enabled, Keep Remote screen available with the lid closed (on by default,
`keepAwakeRemoteDisplay`) asks macOS to wake and hold the display during
that period. This uses battery and can delay automatic locking. Turn it off
to release the display request, or end Keep Awake to release both requests.
Always keep this computer awake alone does not prevent lid sleep. macOS can
still suspend a closed Mac or remove the built-in screen from capture.
With Always keep this computer awake off, Keep awake for working sessions keeps it awake only
while sessions work and for 20 minutes after. Turn off automatically (Low Power Mode, low
battery) applies to all of them (`keepAwakeWhileWorkingSessions`, `keepAwakeDeactivation`).
Draw web pages in the window (Settings > Browser > Pages, off by default; also called Windowless web views) draws every web
page (the Browser and its side panel, Files, Live pages, extension pages and DevTools) as part
of the Ghostex window itself, so menus, tooltips and popups show over pages and pages slide and
clip with the rest of the app; the header's menus, the Browser's menus, Ghostex's right-click
menus and the popover panels (Notifications, Resources, Dev servers, Jobs, Share, an account's
usage and a chat's Links list) then open inside the window instead of in windows of their own. A page you clicked into still gets its keys first; a shortcut
the page does not use goes on to Ghostex. It takes effect after you restart Ghostex (Restart Now shows
under it after a change); turn it off if a page looks wrong or stops responding, from
its row or the Browser's ⋯ menu > Page looks wrong?, which restarts Ghostex. Ghostex turns it
off by itself when pages cannot draw this way: on a computer without graphics acceleration it
draws pages the older way and its row says why; after two starts in a row that ended early it
saves the switch off and says so with Try Again; and when no web page has drawn 20 seconds after
the first one showed, it saves the switch off and offers Restart Now. With Ghostex
closed, `ghostex settings set windowlessWebViews false` applies at its next start, and starting
Ghostex with `GHOSTEX_WINDOWLESS_WEB_VIEWS=0` draws pages the older way for that run
(`windowlessWebViews`). The separate Debugging page sits
in the Settings sidebar's Extensions group and is listed
while its Debugging extension is on (it is by default;
switch it off in Settings > Extensions, or `debuggingHidden`, to drop the page). It starts with Show debug UI controls.
Enable that switch to see Diagnostic logs. Diagnostic logs has one switch per area (terminals,
sidebar, chat, modals, board, remote machines, agent activity, prompt editor,
app lifecycle, server requests, session links, extension panels and a few more) and one Turn logs off after choice (15 min,
1 hour, or 3 days) shared by all of them, so no area stays on longer than 3 days;
warnings, errors, and crashes are always captured. Both rows are Power User Flags: they show
on Experience > Advanced, or while one of them is changed; otherwise the page says how to see
them. Use agent hooks (`useAgentHooks`) moved from this page to Settings > Agents > Power User
Flags, under Read live status (see Agent Hooks).
Open the page with `ghostex settings open --tab debugging`.
Settings that depend on a setting above them have an indented ↳ before their
name. They appear when the parent setting enables them.
In the Settings table of contents, click a page or section title to go there.
Only the small chevron on its right expands or collapses its entries.

Related settings: `sidebarTheme`, `darkThemePreset`, `lightThemePreset`,
`customSidebarTitlebarBackgroundDarknessPercent`, `customSidebarTitlebarBackgroundTintColor`,
`customSidebarTitlebarLightBackgroundLightnessPercent`, `customSidebarTitlebarLightBackgroundTintColor`,
`windowGlass`, `windowGlassSidebarOpacityDark`, `windowGlassWorkAreaTintDark`,
`windowGlassSidebarOpacityLight`, `windowGlassWorkAreaTintLight`, `themeSidebarContrast`, `themeWorkAreaContrast`, `showActivePaneOutline`, the `keepAwake*` rows,
`debuggingMode`.

### When your computer starts (start at login, resume after a restart)

Settings > Power & Sleep > When your computer starts has three switches. **Start Ghostex's
server when you log in** runs Ghostex's background server from the moment you log in, so your
other computers, your phone and coordinators reach this computer while the app is closed (on
macOS it is listed under Ghostex in System Settings > General > Login Items; on Windows it is a
"Ghostex Server" startup entry; on Linux an autostart entry). The two switches under it only work
while it is on, and turning it off turns them off too. **Also open the Ghostex app** opens the
window after the server starts. **Resume sessions after a restart or power loss** continues the
agent sessions that were running when the computer shut down, restarted or lost power, one after
another, each in its own chat with the agent's own resume command, whether or not the app opens.
Sessions you closed or put to sleep, and sessions that had already ended, stay as they were, and
plain terminal sessions come back when you open them. Restarting only Ghostex's server resumes
nothing, because sessions keep running through it.
Settings: `startServerAtLogin`, `openAppAtLogin`, `resumeSessionsAfterRestart`.

### Memory guard (when the computer runs out of memory)

Settings > Power & Sleep > Memory > **Stop sessions that run the computer out of memory** is on by
default. When the system says memory is critically low (macOS's red memory pressure, or Linux's
memory stall and available-memory readings) for 10 seconds, Ghostex looks at the agent session
using the most memory, counting the agent and everything it started, dev servers and test runners
included. It stops the biggest command that agent started (a build, a test run or a dev server)
and tells the agent at once why it stopped, so it can carry on without it. If the agent itself is
the one using the memory, Ghostex restarts it on the same conversation and asks it to carry on.
If memory is still critical 30 seconds later, it stops that whole session, and the card in its
chat has a Resume button. Sessions under 2 GB and apps outside Ghostex are never touched. Each
step leaves a card in that chat and, while **Notify me when it steps in** is on, a notification on
the computer and the phone. A session it stopped shows a red dot in the sidebar until it runs again;
open it to see what was stopped and press Resume. Both switches sync to all your computers (no
Settings > Sync switch needed), and each computer guards its own sessions; the phone has them under
Settings > Connection > Memory for each computer. Windows is not guarded yet.
Settings: `memoryGuardEnabled`, `memoryGuardNotify`.

## Data folders

On macOS and Linux, Ghostex keeps its settings, sessions, chat history, pasted
images and logs in `~/.config/ghostex`, `~/.local/state/ghostex`,
`~/.local/share/ghostex` and `~/.cache/ghostex` (one folder when `GHOSTEX_HOME` is
set). These folders are private to your account: each time Ghostex starts it makes
them readable only by you, so other accounts on the computer cannot open them.

Ghostex's app, CLI and agent hooks reach its service on this computer with a private
access token. Before sending it, they check that the program listening on the
service's port (127.0.0.1:58744 by default) belongs to your account. If another
account holds the port, they send nothing and say "Another account on this computer
is listening on 127.0.0.1:…"; stop that program, then start Ghostex again.

## Disk space and automatic cleanup

Ghostex deletes old files it made by itself, once a day, so its data folders do not keep
growing. It removes screenshots agents saved more than 60 days ago (folders named
`release-*` or `youtube-*` are kept, and images you pasted into chats or board cards are
never removed), published Live pages after 90 days, log files nothing has written for
14 days, crash reports after 30 days, backups taken before a data migration after 30 days,
Ghostex's copies of compressed Codex chats nobody opened for 30 days (opening the chat
again rebuilds its copy), and closed sessions idle for 90 days from the closed sessions
list (pinned and favorite sessions stay, and the agent's own conversation files are not
touched). There is no setting for it.

## Storage (what fills each computer's disk)

Storage shows what takes the space on each of your computers and cleans up what Ghostex
leaves behind. Click **Storage** in the rail's ⋯ menu and press Install, or install it
in Settings > Extensions > Storage (it downloads a small disk
scanner for that computer); the **Storage** button then shows on the rail. It opens a map
of the disk where each box is a folder sized by what it holds, coloured by kind (code,
agent scratch, toolchains, caches, media, documents), with hatching on what is safe to
clear. Click a box to go into it and the path above it (or Backspace or Escape) to go up;
switch the map between Size, Files and Age; pick another connected computer at the top
(it installs Storage there the first time, with your approval). The panel on the right
shows the disk's free space, **Ghostex space** (old worktrees, build output, test copies
and agent temp folders by group) and **Worth a look**. Nothing is removed by marking:
press Space or Ctrl/Cmd-click a box (or tick a row) to mark it, then **Review** lists
what would go, leaves out anything that still holds work, and offers **Delete
permanently** or **Move to Trash** (Ghostex space items always delete; they come back
from git or the next build). Settings > Extensions > Storage also holds the cleanups
Ghostex can run by itself, each off until you turn it on: **Auto clean worktrees**
(merged worktrees, and unmerged ones unused for 14, 30, 60 or 90 days, their unsaved
work saved to a hidden git commit first), **Clear build output in idle worktrees**,
**Remove leftover test copies** and **Clear agent temp folders**; **Warn when a computer is
low on space** (on by default) sends the low-disk notification under 20 GB free, on the phone too; and
**Clean up now…** lists what the switched-on cleanups would remove before it removes
anything. Without Storage or any switch, Ghostex also clears its own old server files after
an update: it keeps the version in use, the one before it and any version an open chat
still uses. The scanner is based on disktree by Tobi Lütke (MIT License). Settings keys:
`cleanUpMergedThreads`, `storageWorktreeIdleDays`, `storageClearBuildOutput`,
`storageBuildOutputIdleDays`, `storageRemoveTestCopies`, `storageClearAgentTemp`,
`storageLowSpaceWarning`.

## Usage analytics

Ghostex sends minimal, anonymous usage analytics to help us continue supporting
and building Ghostex. Only Ghostex's service (`gxserver`) on your local computer
sends them, to PostHog; the desktop app, web UI, and mobile apps never talk to
PostHog directly. Events use a random per-install UUIDv4 (`analytics-install-id`)
instead of your name, email, machine name, or any third-party agent account id.
PostHog performs country-only GeoIP lookup on ingest and discards raw client IP
addresses. A server Ghostex installed on a remote computer over SSH
(`analytics-role: remote`) sends strictly 0 events ever.

On a brand-new install, Ghostex holds all outbound analytics flushes so zero
bytes leave your computer until first-run onboarding finishes or is skipped.
Daily summary events (`heartbeat`, `session_mode.daily_rollup`, and
`settings.snapshot`) and weekly active counts (`install.weekly_count`) are
strictly activity-gated: they are only emitted when a Ghostex client (desktop,
web, or mobile) or an agent session was actively used in that window, so an
idle background daemon never phones home.

Ghostex has three telemetry states:

1. **Full anonymous analytics (default ON):** Shares anonymous usage counts,
   OS/version, and closed-enum feature usage, plus `install.weekly_count`
   (`analytics_enabled: true`).
2. **Settings switch OFF (`analyticsEnabled: false`, on onboarding's You're all set
   screen or in Settings > About):** Stops all usage and feature tracking immediately, drops
   queued product events, and wipes `analytics.state.v1` detail fields (retaining
   only `lastWeeklyCountAt`). Ghostex discards the full analytics ID and creates
   a fresh random UUIDv4 for the weekly count. The ID stays stable while the
   switch is off. Turning full analytics back on discards the weekly ID and
   starts full analytics with a fresh ID. Ghostex sends at most 1 anonymous
   weekly active count (`install.weekly_count`: weekly UUIDv4 + `analytics_enabled: false` +
   `$process_person_profile: false`, zero other properties, only when used that
   week). Your choice is preserved across "Reset all settings to defaults".
3. **Complete opt-out (`DO_NOT_TRACK=1`, `GHOSTEX_TELEMETRY_DISABLED=1`, or
   `--no-analytics`):** Sends strictly 0 events ever (stops even the weekly
   active count completely), deletes the entire `analytics.state.v1` state row
   from SQLite, and removes both `analytics-install-id` and `analytics-weekly-id`.

What is collected, all validated against a closed schema in
`server/src/telemetry/taxonomy.rs` (see `ANALYTICS.md` in the repository root
for the full table):

- App and client activity: that the desktop app started (its version, and on
  Linux the desktop environment and session type, such as GNOME on Wayland),
  which views or phone screens you open, that a session started or a prompt was
  sent and with which known catalog agent (unknown custom agents collapse to
  `custom`; custom binary or script names are never sent), and that a phone or
  the web app connected.
- Onboarding and reliability: zero-PII first-run onboarding milestones
  (`onboarding.step`: `started`, `cli_detected`, `project_added`,
  `project_opened`, `first_session`, `first_prompt`, `completed`, `skipped`)
  and closed reliability failure categories (`reliability.error`, such as
  `cli_not_found`, `session_launch_failed`, `zmx_attach_failed`, or
  `provider_auth_failed`, and for a failed agent start which step failed:
  `launch_refused`, `start_command` or `agent_not_started`; never error
  messages, paths, or stack traces).
- Session modes: whether Antigravity, Claude Code, and Codex are set to Native
  or Terminal mode (`session_mode.state`), switches between them
  (`session_mode.switched`, with whether the chat was starting, failed to
  start, ready, or working when it was switched to Terminal), and a daily
  active rollup
  (`session_mode.daily_rollup`).
- Boosts: when a message goes out with Boosts, which of Ghostex's built-in
  Boosts it had and a bucketed count of your own; never your own Boosts' names
  or prompts.
- Extensions: installs, uninstalls, and switching an extension on or off, named
  only when it is a built-in extension or one from the official Ghostex Store
  (with its version); your own extensions are counted in buckets, never named.
- Feature use (`feature.used`): that a Live page was published or opened, a
  coordinator was created or started a thread, a saved prompt was created or
  used, and that prompt-history Find was opened, searched or a result picked;
  never the page, prompt, goal or search text.
- Coordinators (`coordinator.started`, `coordinator.upgraded`, and
  `coordinator.daily` once per active day): the coordinator version (such as
  2.1, and the version it moved from), its catalog agent, its model family
  (such as opus or gpt; any other model is `other`) and how many threads it
  has; never its title, goal, project, messages or paths.
- Once per active day (`heartbeat` and `settings.snapshot`), what your setup
  looks like: your computer's operating system and major version (on Linux the
  distribution and numeric version for known distros, the desktop environment,
  and whether it runs in WSL), counts (projects, sessions, workspaces, other
  computers, your own Boosts, extensions), which catalog agents you use, and
  notable allowlisted settings such as Appearance, the colour presets,
  Transparency and its strengths, the sidebar kind and its main options, Boosts
  on or off, Lean Codex workers, and whether a newer Ghostex is waiting (and
  whether it is a new major version) and Keep this machine up to date is on.
  Numbers such as tints, zoom, and sidebar
  width are sent as ranges, and a background picture or video only as "set or
  not".
- Accounts: bucketed counts of Claude, Codex, Cursor, and Copilot
  accounts, and the plan tier Claude and Codex report for them (such as Pro,
  Max, Team, or Plus); never emails, account names, org names, or account ids.

Never sent: prompts or messages, code, file paths, project, session, or
workspace names, email addresses, account names or ids, custom CLI/tool names,
custom extension names, custom Boost names or prompts, your computer's name,
theme hex colours, the picture or video you chose, raw client IP addresses
(discarded by PostHog after country-only GeoIP), or anything you typed into a
setting.

To turn usage tracking off or stop all events completely:

- **Settings switch (stops usage tracking; keeps 1 anonymous weekly count):**
  Turn off **Share 100% Fully Anonymous Usage Analytics to Support Ghostex
  Development** in **Settings > About**, or Share anonymous usage data on
  onboarding's You're all set screen (sets
  `"analyticsEnabled": false` in `native-sidebar-settings.json`).
- **Complete opt-out (0 events ever, stops even the weekly count):** Start
  Ghostex or `gxserver` with `DO_NOT_TRACK=1`, `GHOSTEX_TELEMETRY_DISABLED=1`,
  or `--no-analytics`.

To inspect live outgoing payloads, open **Settings > About** and click **View
what's sent**, or set `GHOSTEX_TELEMETRY_DEBUG=1` on `gxserver` to log the full
outgoing JSON batch payloads to stderr.

Quit Ghostex first when using launch flags or environment variables: a Ghostex
that is already open ignores a new launch's options. On a Mac, for example:
`open -a Ghostex --args --no-analytics`, or
`launchctl setenv GHOSTEX_TELEMETRY_DISABLED 1` once so every Ghostex you start
from the Dock gets it until you restart the computer. On Windows and Linux, run
Ghostex with the flag or the variable from a shortcut or a terminal. The app
passes it on to Ghostex's service, including one that is already running, which
then stays off until it stops. A `gxserver` you run yourself
(`gxserver --no-analytics`) takes the same option.

## Sending feedback

Send Bug / Feedback with AI, in the sidebar's menu right under Join Discord, or the
"Report a bug or feedback" bar at the bottom of the sidebar (above the
account usage), opens the feedback pop-up. The bar's × hides it for good on that
computer and opens the sidebar's menu once with its Send Bug / Feedback with AI row
pointed out. Enter your GitHub username first ("name" or "@name");
it is required, the issue starts with "Reported by @name" so GitHub tells you
when it is fixed, and Ghostex remembers it for next time. Then write what is
broken, confusing or missing and paste screenshots into the text box with Cmd+V
(Ctrl+V on Windows and Linux), or drag image files onto the pop-up (desktop
app only): up to five PNG, JPEG or WebP images of 5 MB each; a larger PNG
screenshot is scaled down to fit. Review then shows the exact
GitHub issue, title and description, and you can edit both before Send; Ghostex
adds your screenshots and a line with the app, its version and your operating
system. The issue is public on the Ghostex GitHub, and after it is sent Open
Issue takes you to it. Cmd+Enter (Ctrl+Enter) moves to the next step and Escape
closes the pop-up. It works in the desktop app and in the web app.

"Collect details with AI to help the developer" is on each time the pop-up opens; turn it off
for one report to review and send it yourself. While it is off, a note says that
reports with an agent's details get fixed within 1 day and help Ghostex improve
faster, and that what the agent gathers stays private until you edit and confirm
the post. While it is on
the button is Start Agent: it
opens a new session with the agent for Ghostex's own prompts (Settings > Agents) on the
model its new sessions start on. An Agent row under the switch shows that agent
and model before you start (the info icon says where they come from); click it
to pick another agent or model for bug reports, which Ghostex remembers for the
next report until you choose Use the agent from Settings. The phone shows the same
row. The session opens in the Ghostex config folder
(`~/.config/ghostex`, shown in the sidebar as its own project, "Ghostex config"
unless you already had one there), which Ghostex trusts for every agent so no
folder-trust question stops it. Each report keeps its screenshots, notes and
draft in its own `feedback/<time>/` folder there. The agent gets your message,
username and screenshots, reads this computer's Ghostex version,
settings and logs, looks into the problem and tries to reproduce it without
changing anything, keeps tokens, passwords and your files' contents out of the
issue, then shows you the whole draft in the chat and posts it once you say yes.
It files the issue with `ghostex feedback send --title <text> --body-file <file>
--github-user <name> [--image <file>]...`, which you or any agent can also run
by hand (`--dry-run` prints what would be sent without posting). `--attach
<file>` adds up to three files of 2 MB each (.txt, .log, .md, .jsonl, .json or
.zip; zip anything else), linked under Attachments on the issue and public like
it. To add more to an issue you sent from this computer later (a new log, an
answer to a question on the issue), run `ghostex feedback comment --issue
<number> --body-file <file> [--image <file>]... [--attach <file>]...`: it posts
your follow-up as a comment there. Ghostex keeps each sent issue's follow-up key
on this computer; `--json` on send shows it as `followUpToken`, and `--token
<key>` uses it from another computer. If a newer Ghostex is out, the agent
mentions it but files the report anyway. Ask Ghostex
AI files reports the same way: `ghostex feedback brief --github-user <name>
[--image <file>]...` gives it a report folder and this agent's own steps. When the
session you are looking at (or, with none focused, the active project) is on a
connected remote machine, the agent starts on that machine instead, in its own
Ghostex config folder, and reads that machine's version, settings and logs; the
switch's description names the machine. If that machine is not connected, Start
Agent says so instead of starting on this computer. Start Agent waits until the
agent has your report, usually a few seconds. If the agent can't start (it isn't
installed or signed in, or it isn't ready after a minute and a half), the pop-up
says why in plain words, closes that session and turns the switch off, so you can
still send your report without the agent.

When a chat message cannot reach the agent because Ghostex cannot see its input
box, the "Message not sent" card has Copy Report, and so does the chat box while
its Terminal View button is red (it clears by itself once the input box reads
again). It copies a report of what Ghostex sees in that session to the
clipboard: the whole terminal screen as Ghostex reads it, whether the input box
is ready and why not, the terminal's size, the session's waiting messages and
recent send problems, and the Ghostex version and operating system. It names
nothing about you: the session's name and id, the project's name, folder paths,
your user name, emails, account names and other ids are left out or masked
(shown as `<path>`, `<email>` and the like), including on the screen. A toast says
it was copied, and Send Bug / Feedback opens with "Collect details with AI to help
the developer" on, so you can paste the report there and send it to us as a GitHub
issue. The phone's chat has the same button.

If Ghostex's background service (gxserver) is not answering on this computer,
Review, Send and Start Agent cannot go through it. The desktop app then offers
"Open a GitHub issue in your browser": it opens a new issue on the Ghostex GitHub
with your message and this computer's startup diagnostics filled in. Your user
name, home folder, computer name, saved remote machines, addresses, emails and
tokens are removed first. Nothing is posted until you press Create on GitHub. A
long report has its diagnostics shortened to fit in the link, and the issue says
so; a message too long even on its own is put on your clipboard for you to paste.

If the desktop app closes unexpectedly, the next time you open it a window says
"Ghostex closed unexpectedly" with one line on what happened and the day it
happened. On a Mac, a crash in native code from more than 14 days ago is not
offered. "What's sent" shows the whole report: where it crashed and the error,
the Ghostex version, how it was installed, your system and computer model, when it happened, and the
last lines of Ghostex's own log. Your home folder, file paths, emails, tokens
and keys are removed first, and your chats, files and terminal text are never in
it. You can add what you were doing. Send report files it as a public issue on
the Ghostex GitHub through feedback.ghostex.dev (no GitHub account needed) and
then shows the issue number; the same crash from many people goes to one issue.
Don't send drops it, and either way that crash isn't offered again.

On the phone, Send Bug / Feedback is in the menu at the top of the Sessions
screen, under Settings. It has the same form: your GitHub username (required,
remembered), the message, up to five screenshots from your photo library or
pasted with Paste Image, and the same Review step. The phone posts the issue
itself, so it works even when it cannot reach your computer. While a computer is
connected, "Collect details with AI to help the developer" is there too, on by default, with
the same note while it is off: Start Agent starts the agent on that computer and opens its chat
on the phone.

If the phone app closes unexpectedly, it can save a crash report on the phone
(what went wrong, the app version, the phone model and the screen, when known);
nothing is sent on its own. The iPhone features described below need an app
build with the crash-report updates; older builds may not have them. With
those updates, the iPhone also keeps the native crashes that
iOS reports to the app later; for those iOS gives only a time range, not the
exact time. The next time you open the app, a card at the bottom says it closed
unexpectedly, once per crash: Send Report opens Send Bug / Feedback with it
attached, and Dismiss keeps the report on the iPhone and deletes it on Android.
Names of your computers, addresses, usernames, emails and keys are removed
first; Show Report displays the cleaned text, and Review shows the exact issue
before you send it. If you started the agent instead, it removes anything
personal it still finds. A saved report you have not sent can also be attached
later with Attach Crash Report in Send Bug / Feedback.

On the iPhone, Settings › Connection › Troubleshooting › Crash reports lists the
saved reports, newest first, and the phone keeps the 5 newest. Open one to Copy
its cleaned text, Share it as a text file or Delete it; Delete All Reports
removes every report after asking. Copy and Share replace the computer and user
names, addresses, emails and keys they recognize, so read the text before you
share it. Keep crash reports is on by default; turning it off deletes the saved
reports, after asking when there are any, and the phone saves none until you
turn it on again.

## Media Gen (images, image edits, and video)

**Media Gen** lets you and any coding agent (Claude, Codex, Antigravity, OpenCode, and others)
generate images, edit images, and generate video from one place. Open the **Media Gen** page from
the left rail to browse every generation and run quick generations, or open **Settings > Media Gen**
(`ghostex settings open --tab mediaGen`) to manage providers, API keys, default models, and
spending caps.

Providers include direct APIs (**OpenRouter**, **Google AI Studio / Gemini** — usable with monthly
Google AI Pro/Ultra Cloud credits — and **fal.ai**) plus ToS-clean subscription CLI workers
(**Antigravity `agy`** with built-in Nano Banana and **Codex `codex`** with built-in GPT Image,
included in your plan at $0 direct API spend). API keys are sealed in Ghostex Vault (or read from
1Password `op://` references) on your main computer and are never shown to agents.

For each kind (Image, Image edit, Video) you can pick a **Main** model and a **Secondary**
fallback model; if Main fails, Ghostex automatically tries Secondary. If no default is set yet,
Ghostex asks you in chat with options and a custom input box and saves your pick. Because video
cost and quality vary widely across OpenRouter, fal.ai, and Google AI Studio, **Ask which video
model each time** is on by default. Paid single calls above **$0.25** or exceeding the **$5.00**
daily cap ask for confirmation first.

Your keys, defaults, spending ledger, and unified gallery live on your **main computer** (by
default the main computer of Settings > Sync). Secondary computers and your phone forward Media Gen
setup and generations there automatically, so you only configure providers once and see every
generation from every computer in one gallery. Agents use `ghostex media image|edit|video|models|status|history|defaults` (`ghostex media guide`).

Related settings: Settings > Media Gen (`mediaGen`), `ghostex media --help`.

## Answering the common questions

- "Generate images or video from an agent": configure providers in Settings > Media Gen, open the
  Media Gen rail page for the unified gallery, or run `ghostex media image|edit|video` (`ghostex media guide`).

- "Make Claude control Codex": see Agents, actions, and orchestration.
- "Match the terminal width to the chat": `ghostex settings set
terminalViewWidthMode match-chat`.
- "How do I annotate a Browser page or Markdown file": Browser pages use
  Agentation in the Browser toolbar (see Views, Browser); Send attaches a
  picture of each annotated spot. HTML files in Files: Annotate in the file's
  header (see Views, Browser). Markdown files use
  Files: select text (with the mouse, or the keyboard and then the Annotate
  hotkey) to comment or mark Looks good, Clarify, or Needs tests,
  then Send to the last-clicked session (see Views, Files).
- "Update everything" or "update my agents": Settings > Updates has Update all
  (`ghostex settings open --tab updates`); see Updates. One agent CLI alone:
  `ghostex agent-cli update <agent-id>`.
- "Use Ghostex from my phone or another computer": see Remote machines, web,
  and mobile, then `ghostex settings open --tab remote`.
- "Have my coordinator run work on my other computer": connect that computer
  (Settings > Devices > Computers this machine connects to, Agent access on), then tell the
  coordinator "run this on <computer name>"; see Coordinators, Threads on
  another computer.
- "Run an agent on a schedule": see Automations; open the Automate view or
  drive `ghostex automation-save`.
- "Play a sound and notify me when an agent finishes": `completionSound`
  (any value except `off`), `needsYouSound` (optional separate sound when an
  agent needs you; `same` by default to match `completionSound`),
  `notificationSoundVolume` (how loud, 0 to 100, 30 by default),
  `showMacOSAttentionNotifications true`, the
  tray icon (always on; remove it from the menu bar itself), and the
  sidebar bell (kept visible with `notificationsTitlebarButtonHidden false`)
  lists every finished turn with what the agent said.
- "What does the Beads view do, and how do I start work on a bead?" (also asked as "What does the Kanban board do"): see Beads view (was Kanban); on the Board, a card's Send to coordinator or Start new session button sends it to the project's coordinator or starts a new session for it (the arrow beside it picks the other way and makes it the project's default), and from the command line `ghostex board start-work <bead-id>` (add `--coordinator --project-id <id>` to send it to the coordinator).
- "Does a coordinator use the Kanban board?": not on its own. A coordinator's Work panel is its own list of work (see Coordinators, Work items and The Work panel); the Beads view shows the Beads issues in the repository (Beads view). Tell the coordinator "use Beads to manage the work" (it reads `ghostex board guide`) or "work the high-priority beads on the board" and it keeps tasks as cards and starts a session for each card; a card you send it from the Board with **Send to coordinator** gets one too. Docs: ghostex.dev/docs/workflows/coordinators.
