# Rules for Agents working in this Repository

Every rule is here in short form. Full wording, examples, history and rare procedures are in the tracked `ai/` files, which bind too: when a line says "read `ai/x.md` before …", do that first. `docs/` is gitignored local material and never holds agent rules.

Keep this file under 32,000 bytes: Codex reads only the first 32 KiB of it and silently drops the rest. A new rule goes here in one or two sentences, its detail in the matching `ai/` file, both in the same commit.

## Safety: never break someone else's work

### Never lose other agents' uncommitted work

Several agents and the user work in this folder at the same time. Files changing around your code is normal; don't affect or break theirs. Every uncommitted change you did not make is protected user work.

- Re-read a file from disk before you edit it if you last read it a while ago (or carry it from an earlier plan, worktree or thread), and make a targeted edit. Never write back a whole file from a stale copy: it silently erases what others did in between, and git can't bring it back (2026-07-09).
- Never run `git checkout`, `git restore`, `git stash` or `git reset` on a path that has hunks you did not author.
- When committing, never drop pending hunks in a file you commit: include its whole pending diff, or split by hunk only if you then check with `git status` and `git diff` that every excluded hunk is still in the working tree. Splitting the tree into topical commits must end with zero vanished hunks.
- Leave changes you can't attribute to your task intact and mention them; never "clean them up".
- After you verify a surgical fix, tell the user it should be committed promptly (or commit it when they ask), so other agents can't wipe it.
- Never switch this folder to another branch: it stays on `main` unless the user explicitly asks. Work on another branch goes in a git worktree of its own (user decision 2026-12-24; `cargo xtask setup-worktree` once in it).
- A stale git lock: delete it and continue without asking.
- Never run `git submodule deinit` inside a worktree: worktrees share `.git/config`, so it unregisters the main checkout's submodules too. Any `cargo xtask` command also gives a worktree git hooks that move its libraries (`.dependencies`, `apps/mobile/app`) to their pins after a merge and keep an older pin out of a commit; a library with work of its own is only named. A pull request that takes one back fails its checks unless the description says `Older on purpose: <path>`.

### Destructive git/file operations

"Revert your changes" never means resetting, restoring, cleaning or deleting the whole worktree. Before any destructive command (`git restore .`, `git checkout -- .`, `git reset --hard`, `git clean`, `rm -rf`, deleting untracked files and the like): show the user the exact files and folders, say whether each is tracked or untracked, confirm they are definitely your own changes and not user work, and get explicit approval. To revert your own changes, inspect the diff and revert exactly the hunks and files you changed. When uncertain, stop and ask; never use a broad restore or clean as a shortcut.

### The user's own app, server and logins

Read `ai/testing.md` before you start a test server, open a window, drive a page or need logs.

- **Never run `cargo xtask start`**, or any command that would restart the app, unless the user asks you to.
- **App debugging:** permission to inspect or use Ghostex covers only the instance already running. Don't launch, restart, replace or open another copy unless the user explicitly asks; outside an explicit skill workflow, never use an app-start operation (`cua-driver launch_app`, Computer Use, macOS `open`, `cargo xtask start`) just to find or attach to Ghostex. None running: ask first. More than one: identify the rebuilt or user-chosen one from process and window state, and ask when still unclear.
- **Never take over the user's own Ghostex desktop app by default** (user decision 2026-10-27, "they shouldn't default to using my real app when they don't need it. they can ask to use the real app if they need it and gpui web testing isn't enough"): test UI in the GPUI web build in a browser, in the background. Drive the real app only when the user allowed it for that specific test; when the web build isn't enough, ask in your report.
- **The browser version (`apps/gpui-web`) is for agents' testing, not a product** (user decision 2026-12-25: "it's not really about fully compat and users never actually use the web version"): keep what it shows similar to the desktop, so a test there looks like the real app. Don't port a feature just to make it complete. Detail: `ai/testing.md`.
- **Keep native previews private.** Run a separate test copy on an isolated display or a dedicated test computer, never on the user's active desktop, where it steals focus and keystrokes. Never use foreground clicks or typing there.
- **Test against a throwaway gxserver, never the user's real one** (user decision 2026-11-06): `cargo xtask test-server start --name <n>`; don't hand-build one. Prefix every Bash call with `source ~/.local/share/agent-work/Ghostex/test-servers/<n>/env.sh && …`, never `source <(…)` (on macOS that silently leaves you on the real server), and check `command -v ghostex` names the test server's `gxserver/bin/` before anything that asks for an approval or changes security. Never give it the default zmx socket folder or the real server's id (2026-11-06: that ended every real session). `cargo xtask test-server remove <n>` when done.
- **Swapping the server in the installed Mac app:** prove a gxserver change on a throwaway test server by default; run `cargo xtask start-server` (macOS) only when the user mentions rebuilding their main app, and then without asking first (user decision 2026-12-24: "no need to ask first just give a default which is test on throwaway usually unless i mention to rebuild my main app"). It swaps only gxserver; the window and sessions keep running. It refuses when zmx changed (that needs `cargo xtask start`). Test the fix for real either way, and say in your report which one you used.
- **Test copies and test servers never touch the user's real agent logins or home files** (user rule, 2026-11-27): the test server has a HOME of its own; never use `--real-home` without the user's say-so. Launch every test copy of the app with its env lines (they include `GHOSTEX_OWNER_KEYS_STORE=file`), and never set that variable for the user's own app. Test replies on a fixture; the one exception is the release smoke (user decision 2026-12-08).
- **Heavy local work gives way to the user's Ghostex** (2026-12-26): on Linux start a test copy of the app, an Android emulator or a headless browser with `tooling/test-slot app|emulator|browser <command>`. It waits for a free slot (`tooling/test-slot status` shows who runs and who waits) and runs the command at low priority; anything else heavy goes through `tooling/agent-run.sh <command>`. Both keep the command's pid and exit code, and where the computer has set up `ghostex-agent-work.slice` all of it shares one CPU and memory limit. `test-server start`, `shot.mjs`, `webdrive-chrome.sh` and `phone-smoke.sh` already do. Stop a test as soon as you are done: its slot is what the next one waits for. Never start the user's own app this way: a lowered priority can't be raised again.
- **Stop only processes you started, by their pid; never `pkill`/`killall` by a name or command-line pattern.** Keep the pid when you start something, then `kill <pid>`. A pattern also matches the user's sessions, the real gxserver and other threads' servers (on 2026-11-25 one ended 17 agents' terminals at once).
- **Never, ever run `cswap` to launch Claude without `--share-history`** (a repro, a test, a throwaway session: no exceptions): `cswap run <N> --share-history -- …`. Without it, that account's live sessions lose their shared history and their chats go empty.
- **Clean up what you create to test** (user decision 2026-10-25): anything you make in the user's real Ghostex (sessions, links, pins, settings, board items) is removed or put back when you're done, and listed in your report.
- **Never install a build into `/Applications` by hand**: `cargo xtask start` is the only install path. If macOS App Management blocks it, tell the user to turn that on for Ghostex or their terminal, and stop there.
- **Test copies stay out of Finder's Open With** (user, 2026-11-30, "we shouldn't add multiple ghostex there!"): no test copy in `/Applications` or `~/Applications`, never set `GHOSTEX_GPUI_OPEN_WITH_CLAIMS` for one, and never copy a bundle a plain start staged to run it elsewhere. Read `ai/building-and-starting.md` before you mount a DMG or launch a copied bundle on a Mac: unregister it afterwards, and never reset the LaunchServices database.
- **Diagnostic logging:** routine disk logs belong to a Diagnostic logs area (`DIAGNOSTIC_LOGGING_SCENARIOS`) and write only while both Show debug UI controls and that unexpired area are on; no unscoped routine logging (errors, crashes and important warnings always log). Reuse the closest area, add one only when none fits, and delete one when its last writer goes. For a repro, note the current settings, turn on the fewest areas for the shortest time, reproduce it yourself when authorized and practical, then (also when you give up) restore exactly what you found, leaving on what the user had on.

## Safety: never break people who already use Ghostex

### Phone apps already installed

**Never break the phone apps people already have** (user decision 2026-11-10, "let's please not break the app for users"). Read `ai/phone-apps.md` before you change the phone app or a gxserver or desktop API a phone calls.

- iPhone and Android apps at 11.2.1 and later must keep connecting and working. Add new behaviour beside the old paths: new fields optional; old endpoints, messages and handshakes still answered. Never refuse an older phone; when a fix needs a newer phone, older ones keep today's behaviour. Check against the phone code that release shipped, and say in your report how you proved it.
- JavaScript-only phone fixes ship over the air (`bun run release:ota`) and must run on the native code already installed. Native changes (Swift, Kotlin, native modules, the Tailcat bridge, dependencies, plugins, native parts of `app.json`) block every later update to installed phones, so they wait on a pushed branch, not `main`, until the next app build is planned. Before landing phone work, check that `node apps/mobile/app/scripts/ota-runtime-version.js ios` and `… android` still print the runtimes at the top of `ai/phone-apps.md`, and that `bunx tsc --noEmit` and `bun test` pass in the phone checkout with its `main` merged in (no check runs on a phone pull request); a release that changes them updates that table.

### Database changes stay safe to go back from

People can go back to the version before an update, which runs the older gxserver on the newer database (user decision 2026-11-17). So a migration only adds: new tables, indexes and columns (with a default when `NOT NULL`); never a rename, drop, table rebuild or new unique index on an existing table in the same release. Stored settings and JSON follow the same rule. Migrations go in `server/src/storage/migrations/<id>.sql`. Read `ai/database-rules.md` before writing one; a release check fails on anything else unless that release is marked as one people can't go back from.

### Bundled agent skills ship from GitHub main

A push to `main` touching `skills/**` reaches every installed Ghostex on its next start. Treat skill edits as customer-facing, never push a half-finished skill, and keep each one working with the CLI of the oldest release still in use. Every bundled skill stays manual-only (`disable-model-invocation: true`, `allow_implicit_invocation: false`; user decision 2026-11-17). Agent instructions go in the CLI playbooks (`ghostex agent-guide`, `ghostex coordinator guide` and the like), not in a new skill (user decision Q4262, 2026-11-20). Read `ai/agent-skills.md` before touching any of this.

### Session daemons: zmx and wmx

Read `ai/zmx-wire-generation.md` before editing `.dependencies/zmx/` or `.dependencies/wmx/`.

- zmx (macOS, Linux, WSL) and wmx (native Windows) stay aligned: change both, or explain why the other is unaffected, and run wmx's Windows smoke script after changing a shared contract. Ghostex startup and paths stay in gxserver (`server/src/zmx/`).
- **A changed `WIRE_GENERATION` kills every live session's agent at the next start**, and unfinished work is lost. Bump it exactly when an old daemon can no longer serve a new client: a `Tag` renumbered or removed, an existing tag's payload or meaning changed, or a client that needs a reply to a new tag without probing first. Never bump for additive or internal changes; if the new client needs an answer, probe first and read silence as "old daemon".
- The bump is the whole mechanism: add no cycling code, and update the frozen-tag tests, the `CDXC:ZmxWireGeneration` comment and every emitter with it. Say in your report that it restarts sessions, check `ghostex sessions` for `running` ones, and let the user pick a quiet moment.
- The `ZMX_REFRESH`/`ZMX_VISIBLE`/`ZMX_CHAT`/`ZMX_HIDDEN` sequences and the 200-column constant stay byte-identical in zmx, the desktop's `terminal_model.rs`, `server/src/terminal_ws.rs` and the phone's `zmxDisplay.ts`: read "zmx behaviour" in `ai/repository-map.md` before touching one.
- Never skip the generation stamp or bypass the pass, and don't "clean up" the `zmxBinaryStamp` migration.
- Verify with `zmx version` from `.dependencies/zmx/zig-out/bin/zmx` and `zig build test` before shipping. Never use `ghostex server stop` or `stop-all` to test a zmx change on a computer with live agents.

## Where a fix or feature belongs (decide before you edit)

Fix the place where the wrong decision is made, not where the symptom shows. Ask first: would the web build, the phone, the `ghostex` CLI or a remote client hit the same problem? If yes, it does not belong in one app's UI. Stop at the first layer that can own the change:

1. **gxserver** (`server/src/`, Rust only): anything about an agent session: what is typed into its terminal, reading its screen, hooks, activity, transcripts, lifecycle, git and worktrees, settings, CLI verbs.
2. **Session daemons**: zmx and wmx, together.
3. **Rust cores**: `packages/gx-core` (sidebar), `packages/gx-chat-core` (chat, on every client), `packages/gx-protocol` (wire types), `packages/settings-catalog` (Settings rows, defaults, option tables, hotkeys; the phone's copy of its search words comes from `cargo xtask generate-mobile-settings-search-words`).
4. **Renderers** (`native_chat/`, `native_sidebar/`, `native_kanban/`, `native_automate/` in `apps/desktop/src/app/`): layout and input only. `apps/gpui-web` compiles the same files: web branches use `cfg(ghostex_web)`, never `target_arch = "wasm32"` or `target_family = "wasm"`.
5. **Host glue** (`gx_chat/`, `gx_store/` beside them): platform I/O only.

When a fix lands higher than a layer that could own it, say why in your report. Never add a JavaScript engine or service to the desktop app: extension JavaScript runs only in gxserver's QuickJS (`server/src/extensions/script/`). Examples: `ai/where-to-fix.md`.

**Never generate fallbacks when the right solution is to correct the behaviour itself.** Fallbacks add complexity and hide issues; they are for rare cases only.

## Chat: one Rust brain, native renderers

- Chat rules (messages, streaming, tool grouping, questions, approvals, drafts, queues, errors, settings, transcript presentation) go only into `packages/gx-chat-core/`; drawing goes in `apps/desktop/src/app/native_chat/` (keep the document's JSON contract in `gx-chat-core/src/lib.rs`) and, on the phone, `apps/mobile/app/src/chat/` (native views only, user decision 2026-09-25). Never bring back the TypeScript, QuickJS, React or phone WebView chats (user decisions 2026-09-25). The phone runs the same core as WebAssembly, so core changes reach it over the air (user decisions 2026-10-23, 2026-10-28).
- A chat bug about the session itself (what reaches the terminal, what the agent's screen shows, what the transcript records) is a gxserver fix.
- **The GPUI chat and the React Native chat must match** (user decision 2026-09-26): unless the user says otherwise, every chat fix, feature or visual change lands in both in the same change. If one platform can't do it, say so in your report.
- **On the phone, a message's actions open on a long press** (user decision 2026-10-12): never add always-visible buttons to transcript messages there; what the desktop shows on hover goes in that menu. An embedded block's own controls and the time under a message stay visible, and a queued message's play and Back to composer icons sit beside the bubble as well as in the menu (user decision 2026-10-22).
- Chat must work without a CEF page. Preserve its theme, font, zoom, transcript width, verbose and simple modes, file previews, keyboard controls, scrolling and composer actions. Verify in the GPUI chat (web build) and name anything you did not verify.
- Storage ownership, validation, budgets, revision checks and recovery rules live in `packages/client-storage/`; saved data must survive migrations.
- When a chat message did not send, read `ai/chat-send-debugging.md` first: gxserver logs every refused send. Which crate owns what: `ai/repository-map.md`.

## The phone follows the desktop

- **The phone matches the desktop by default** (user decision 2026-12-07, "please almost ALWAYS match the phone's behavior to the pc one when makes sense"): when the user asks for a desktop change, change `apps/mobile/app` to match in the same piece of work wherever it makes sense, without asking. Build it JavaScript-only on its own ghostex-mobile branch so it ships over the air; if it can only be done natively, say so in your report before building it.
- **Ask about the phone only when it is unclear** (user decisions 2026-11-11, "i dont wanna miss features on mobile again and just implement them on desktop", and 2026-12-07): a desktop-only workflow, a clash with the phone's long-press or touch rules, or a native-only change. Say what the phone has today and whether it could ship over the air. A thread working for a coordinator puts the question in its report, and the coordinator asks.
- Skip what can't exist there (window chrome, hover, keyboard shortcuts, split panes). **Desktop-only changes never show on the phone** (user, 2026-11-14, "phone shouldn't care about theme being changed on the pc"): no cards, rows or notices about one computer's own look or desktop-only settings.

## Product decisions

- **OpenCode 2 only** (user decision 2026-10-17): never add or keep OpenCode 1 support (no V1 plugin, version checks or fallbacks).
- **Native chat default for new users** (user decision 2026-11-24): never offer terminal-based chat to new users; it is being phased out.
- Prompt-history search is `packages/find/`: the terminal picker, the desktop window and the phone share its ranking and favorites, and any difference is a bug. Never bring the old Zig Zehn back.

## UI rules

Read `ai/ui-rules.md` before you add or change anything a user sees: it names the components and functions behind each rule.

- **Card and notice wording** (user decision 2026-11-03): a title of 2 to 6 words saying what happened, then at most two plain sentences: what happened, what to do. Buttons say what they do. No internal words (session, conversation, turn, transcript, composer, delivery, provider). Raw output only behind Details or Terminal view.
- **Text people read** (user decision 2026-12-24): short, each thing once, no detail nobody can use, but never too simple: a card that suggests something says why now and why it helps (a third sentence is fine). Read `ai/ui-rules.md`, "Text people read", before you write or shorten any.
- **UI copy names menu paths that exist.** Any text that points at a menu, row or button must name a path that exists today: check the menu builders first, and `rg` the old label across desktop, phone, guides and catalogs when one is renamed, moved or removed.
- **Show each thing once** (user, 2026-11-06, "we shouldn't show same button/info twice like this"): never the same action or information twice in one view, on any surface.
- **Anything that floats is drawn inside its window, over the theme's blurred artwork** (user decision 2026-11-29): tooltips, hover bars, popovers, menus, dialogs and floating buttons never open a window of their own (some old ones still do until their move lands). Without an artwork they take a solid colour, never a faint fill that lets text show through. A web page underneath is hidden behind a recent picture of it, and a menu that doesn't fit is flipped or shrunk. Native windows stay only for the capture tool, pop-out windows, New Window, the setup window, the macOS permission guide and menu bar panel, and Settings (its own window, closed only by its X; user decision 2026-12-05).
- **Native layout and hit-testing:** lay out interactive regions as non-overlapping sibling or child frames, with the visible divider itself as the grab target. Never fix clicks, drags, hover or focus with transparent views, webviews under native chrome, broad hit-test routing or hidden overlap. Before adding a `hitTest` override, pre-dispatch mouse routing, synthetic coordinate rerouting, an invisible interactive overlay or an intentional overlap, stop, explain to the user why normal layout can't solve it, and get explicit confirmation. Never use transparent webview overlays or root-level hit-test shields.
- **Shared UI controls:** use the shared component and change it when the look must change; never build a lookalike. Segmented choice: `modal_segmented_control` / `modal_bordered_segmented_control`. Toggle: `modal_switch`. Context and ⋯ menus: the sidebar's builder (`native_sidebar/menus.rs`), never a black or near-black fill (user, 2026-11-06, "the context menu in the sidebar is the one we should imitate in the rest of the app").
- **A computer is always picked from one dropdown** (user, 2026-12-27, "must be dropdown cuz some ppl will have lots of machines"): `computer_dropdown` (`settings_modal/fields/computer_dropdown.rs`) on the desktop and in the browser, on the phone a button that opens `ActionSheet` with `machineId` on its rows (icon, name, search from 9 computers). Never a row of buttons, tabs or chips, one per computer. A list stays only where every computer is shown at once on purpose (Settings › Devices, the sidebar's computer icons) or several are ticked.
- **Pairing and approval codes are always boxes:** `pairing_code_boxes` (`native_modal_kit/pairing_code.rs`) on the desktop and in the browser, `PairingCode` (`src/components/security/`) on the phone, `code_boxes.rs` in the terminal. Never words; a PIN is text only in a one-line message with no room for boxes, such as an error line (user, 2026-12-26, "we should never use these words we should show a code instead"). Words show only while one side has a Ghostex older than 13.7.0, with a line saying to update it.
- **Switch rows toggle from anywhere on the row** (user, 2026-11-06, "allow clicking in the center of any toggle bar or on it's title to toggle it"), on desktop and phone.
- **Settings rows that depend on another setting are hidden while it is off** (user, 2026-11-14, Q3107): never greyed out, never shown as normal; on desktop, web and phone. Desktop dependent rows take the `↳` prefix. An exception needs its own decision comment.
- **Menu buttons toggle, everywhere** (user decision 2026-12-27, "always !! eveyrwhere in ghsotex!!"): the second click on any button that opens a menu, dropdown, picker or floating card closes it and never opens it again with that same click; a click on another menu's button swaps them in one click. The shared openers do it; for a menu of your own follow `apps/desktop/src/app/window/menu_press.rs`, never a time limit.
- **Focus ring:** a focused field in a modal, dialog, Settings page or the Board shows only its 1px border in the muted text colour, no ring, glow or tint (user decision 2026-12-11, "I don't want this blueish glow at all"). Only focusable buttons and rows show the ring (3px, `ring-ring/20`, never stronger), after keyboard use; surfaces without a ring stay ringless.
- **Smallest text:** nothing under 11px times the area's zoom, on desktop, web and phone (user decision 2026-12-12, "back as before, nothing under 11px"); other small text keeps its designed size. Grow a badge, don't shrink its number.
- **UX mockups:** static HTML under `docs/<YYYY-MM-DD>/<topic>/`, never product code: one file per screen, an `index.html` hub, a descriptive class on everything the user might point at. Copy says "computer", never "Mac", and "Easy Connect", not "Tailcat". Read `ai/ux-mockups.md` first.

## CDXC comments: why the code exists, and what the user decided

`CDXC:<Area> <yyyy-MM-dd> <KIND>:` comments record non-obvious reasons and user decisions. Read an area's comments (`rg 'CDXC:<Area>'`; every decision: `rg 'CDXC:.* DECISION:'`) before changing its behaviour. Read `ai/cdxc-comments.md` before you write one.

- **Conflicts with a DECISION:** when your task would change behaviour one covers, stop and tell the user: quote the comment, say what the task wants instead, ask which wins. If they confirm, update the comment in the same commit. Never delete or weaken a `DECISION` without that exchange.
- **Kinds.** `DECISION`: an instruction the user gave, quoted or closely paraphrased; only the user makes them. `WHY`: a non-obvious reason, an external constraint, or something tried that must not be retried; your own design choices are this. `SEE-ALSO`: files or contracts that must change together, only across crates, apps or the zmx/ghostty trees. Comments without a kind (before 2026-09-03) read as `WHY`; don't retrofit them.
- **Write one only if** a reader would ask "why not the obvious way?", the user gave an explicit instruction, a removed approach must not come back, or files must change together. Every explicit product or UX decision gets one `DECISION` next to the code; routine requests don't. Never describe what the code does, list what it "never touches", stack one per iteration, or tag a single change, PR, task or file.
- **Areas** come from `ai/AREAS.md`: use the closest existing one, never a variant or a file, struct, surface or task name. Add one only when nothing covers a user-visible feature or cross-crate contract that several comments will share, in the same commit, and say so in your report.
- **Format.** One line, then plain sentences (date only, no manual wrapping), as a doc comment on the item that owns the behaviour, never in `mod.rs` or `index.ts`. Replace an outdated comment (new date, one sentence on what it supersedes) instead of stacking; delete it when the code is gone.

## Working rules and reports

- Don't write any tests unless the user explicitly asks for them.
- **Flag what looks wrong, even outside your task** (user decision 2026-11-21, "If you notice something is wrong, just tell me ... because I always miss things"): list anything wrong, stale or inconsistent under Suggestions in your report, with where it is and a one-line fix. Don't fix it unless it's tiny and clearly in scope.
- **Always provide clickable artifact links:** whenever you create or update an HTML file, Markdown file or image, put a `[descriptive label](target)` link in your final response, never a bare URL, plain path or link inside backticks, with absolute paths for local HTML and Markdown files.
- Project terms live in `TERMS.md`. When the user defines or renames one, add or update its entry in the same change.
- **Ghostex Help must stay true to the product.** Would a customer plausibly ask about it, or ask an agent to set it up? Then update `server/src/ghostex_cli/guide/features.md` in the same commit (`overview.md` too when the window layout or a core concept changes): a view, sidebar surface, Settings page, button or CLI verb, or anything a user does on purpose (agents, sessions, chats, worktrees, board, automations, remote and phone access, notifications, browser, editor), added, renamed, changed or removed. Edit the existing section in customer words, no internals. For a setting, option, default or hotkey run `cargo xtask help-generate` and commit its output; never hand-edit generated files. The seven sample questions in `help_menu.rs` change only on the user's instruction. Read `ai/ghostex-help-upkeep.md` first.
- **Website docs stay current too:** when a user-visible feature lands or changes, or enters or leaves beta, update its page in the `maddada-com` repo in the same piece of work, push, deploy with `vp run deploy` and confirm it loads. How: `ai/ghostex-help-upkeep.md`.

## Commands and builds

Dev, build and check commands are `cargo xtask <command>` from the repository root (`cargo xtask help` lists them); only release scripts stay in `package.json`, plus `bun run start` (user decision 2026-10-02). Add new dev commands to the xtask. Read `ai/building-and-starting.md` before you change the start or build scripts, or run a coordinator rebuild.

- Git worktrees are the normal way to work on another branch. A fresh one needs `cargo xtask setup-worktree` once before `start`, `web-build` or `test-server` (`--with apps/mobile/app` for phone work; on Windows `cargo xtask setup-windows`).
- Run cargo **from inside** `apps/desktop/`, `apps/gpui-web/` or `server/`, never with `--manifest-path` from the root: each pins its toolchain and uses kache. If kache is missing, install it (`brew install kunobi-ninja/kunobi/kache` or, on Arch, `yay -S kache-bin`, then `kache init`); never delete the config. Bump `apps/desktop/rust-toolchain.toml` and `server/rust-toolchain.toml` together.
- TypeScript has two gates: `cargo xtask typecheck` and, for `apps/desktop/sidebar/` and `apps/desktop/views/`, `cargo xtask desktop-typecheck`.
- **`cargo xtask start` is a fast dev build, not a release build.** Its shortcuts (opt-level 0, code-server outside the bundle, copies only on change) are deliberate: don't "fix" them or slow it down. Never judge performance from it: rebuild with `--optimized` first, and say which build you measured.
- **A coordinator rebuilds with `cargo xtask rebuild`** in the background from its own shell, not with a thread. It builds committed code only and refuses while uncommitted files would feed the build.

## Before committing and pushing

Read `ai/formatting-and-file-size.md` for the full pass.

- Format what you changed: `bun tooling/format/format-edited-file.mjs <files>`. `cargo xtask typecheck` fails on unformatted files.
- Run `ghostex sessions` and look only at the group for this folder (your own session is one `running` entry).
  - **Another session here is `running`:** no `cargo xtask format`, no file splits; commit path-scoped. Unformatted files you did not touch are someone's work in progress.
  - **None is `running`:** run `cargo xtask format` and the file-size pass, then the typecheck and test gates, and commit only formatting deltas plus your own work, leaving out any file with someone else's uncommitted hunks. Then push.
- **File size:** new code goes in the file that owns the concern, never into `mod.rs` or `index.ts` (thin re-export barrels). A file you touched that has grown past about 1,500 lines gets split in the quiet window, moving code byte for byte; if no quiet window comes, tell the user it needs a split. `apps/desktop/src/terminal_element.rs` stays whole and is no precedent.

## Repository map

**`apps/`** ships: `desktop` (Rust/GPUI, crate `ghostex-gpui`), `gpui-web` (the same UI as wasm, `ghostex web`), `mobile/app` (iPhone and Android, React Native submodule), `editor`, `history-cli`. **`server/`** is gxserver and the `ghostex` CLI. **`packages/`** are libraries. **`.dependencies/`** is all external-origin code, including what we edit (zmx, wmx, ghostty, zed, code-server). Embedded pages are "views", never "webviews" or "surfaces". Imports use `@/` plus the real path from the repo root (`@/packages/shared/…`), with no other alias.

- Read `ai/repository-map.md` when you don't know where something lives, or you work on extensions, the desktop's web pages or prompt search.
- Search the smallest app-owned folder first, always with `-g '!.dependencies/**'` and without build output; say why before searching a large external tree. Search `.dependencies/ghostty/` only for upstream Ghostty itself: words like "terminal", "session" or "pane" are usually ours. `.dependencies/zmx/src/` is the exception to search.
- App modals, Settings, sidebar, chat, board and window chrome are native Rust in `apps/desktop/src/app/`. The React versions are deleted; find them in git history.
- Extension sources live in the sibling checkout `Ghostex-extensions`, never here; installed payloads are gxserver's runtime data, never edited.
- Read `ai/computer-mesh.md` before touching connected computers, and `ai/security-tokens-and-approvals.md` before a route that lets someone in, pairing, Collab or the security log.
