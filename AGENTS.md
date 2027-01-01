# Rules for Agents working in this Repository

Keep this file under 8,000 bytes; `cargo xtask typecheck` checks it. Agents cut a long one from the end (Antigravity after 24,000 bytes, Codex after 32,768) and pay for it at every step. Only what every thread needs goes here; a rule for one area goes in that area's `ai/` file. `docs/` is gitignored and never holds agent rules.

## Read the file for your job first

These rules stand only in their files. Open the file first; it binds like this one.

- `ai/ui-rules.md`: before you change anything a user sees or reads, or fix a click, drag, hover or focus
- `ai/chat.md`: before you change the chat, on any client
- `ai/phone-apps.md`: before you change the phone app, anything a phone calls, or anything visible on the desktop. Phone apps people already have must keep working.
- `ai/testing.md`: before you start a test server, test app, browser or emulator, or read or add logs
- `ai/database-rules.md`: before you write a migration or change anything stored. A migration only adds, so people can go back a version.
- `ai/zmx-wire-generation.md`: before you edit zmx, wmx or a `ZMX_…` sequence. A changed `WIRE_GENERATION` ends every live session.
- `ai/agent-skills.md`: before you edit `skills/**` or what Ghostex tells its agents. They reach installed apps without a new release.
- `ai/security-tokens-and-approvals.md`: before you touch pairing, sign-in, Collab, the security log or a route that lets someone in
- `ai/computer-mesh.md`: before you touch connected computers
- `ai/cdxc-comments.md`: before you write a `CDXC:` comment
- `ai/building-and-starting.md`: before you change a dev command, build or start script, copy an app bundle, judge speed or rebuild as a coordinator, or when kache is missing
- `ai/ghostex-help-upkeep.md`: before you finish something a customer could ask about, or a setting, default or hotkey
- `ai/repository-map.md`: when you look for code, or work on extensions, desktop web pages or prompt search
- `ai/chat-send-debugging.md`: when a chat message did not send
- `ai/ux-mockups.md`: before you make a UX mockup

## Working

- Work in a git worktree of your own, never in the main folder. Run `cargo xtask setup-worktree` once in it (`--with apps/mobile/app` for phone work). All worktrees share one `.git`: never use `git stash` or `git submodule deinit`.
- Before you delete, reset or overwrite anything you did not make, show the user the exact files and get a yes. "Revert your changes" means only the changes you wrote, never `git reset --hard` or `git clean`.
- `cargo up` is the user's own command: it gets the newest `main`, builds it and installs it over their Ghostex. When they ask how to get the latest, name it.
- Never run `cargo up`, `cargo xtask start`, or anything else that opens, restarts or replaces the user's Ghostex, unless they ask.
- Test in the web build or a separate test copy, in the background, on a throwaway server (`cargo xtask test-server`), never in the user's own app, on their server or with their logins. When that isn't enough, ask in your report.
- Stop only processes you started, by pid. Never `pkill` or `killall` by a name or pattern: on 2026-11-25 one ended 17 agents' terminals.
- Prove a change by using it the way the user would. Write a new test in code only where nobody can see the fault: lost chats or data, database changes, sync between computers, pairing and security, or a bug that already came back (user decision 2026-12-25).
- Run cargo from inside `apps/desktop/`, `apps/gpui-web/` or `server/`, never with `--manifest-path` from the root: each pins its toolchain. Other commands are `cargo xtask <command>` from the root (`cargo xtask help`). On Linux start heavy builds and tests with `tooling/test-slot build <command>`: it waits for its turn, so the user's Ghostex stays fast.
- Before you commit: `bun tooling/format/format-edited-file.mjs <files>`, then `cargo xtask typecheck`, and `cargo xtask desktop-typecheck` for `apps/desktop/sidebar/` or `views/`.
- An ordinary change doesn't wait for GitHub (user decision 2026-12-28). Commit, then run `box-check` when your brief names it: it runs the type checks, clippy and the tests of the parts you changed on cloud boxes, in 1 to 9 minutes. Without it, run them yourself with `ghostex cloud run -- <command>`. All green there and tried once: merge. The pull request's own green says nothing here, because GitHub runs the tests on main afterwards; if your change turns it red, fix or undo it at once.
- These still wait for the pull request's own checks and a second agent's read: the database and migrations, lost or doubled chats and messages, sync, pairing, sign-in, security, installers, releases and workflow files (the paths: `careful` in `tooling/pick-test-jobs.sh`). GitHub's checks don't compile code that only macOS or Windows builds: build it on such a computer before you merge.
- New code goes in the file that owns the concern, never in `mod.rs` or `index.ts`. Splitting a file that grew past about 1,500 lines is a pull request of its own (`ai/formatting-and-file-size.md`).
- Tell the user what looks wrong, even outside your task, under Suggestions: where it is and a one-line fix (user decision 2026-11-21). Don't fix it unless it's tiny and in scope.
- In your report, link every HTML, Markdown or image file you made or changed as `[label](absolute path)`.
- Project words are in `TERMS.md`; update it when the user names or renames one.

## Where a change belongs

Fix the place where the wrong decision is made, not where the symptom shows, and never add a fallback where the behaviour itself should be corrected. If the web build, the phone, the `ghostex` CLI or a remote computer would hit the same problem, it is not a fix for one app's UI. Stop at the first layer that can own the change, and say why in your report if you went higher (`ai/where-to-fix.md`):

1. gxserver (`server/src/`): everything about an agent session, git, settings, CLI verbs.
2. Session daemons: zmx and wmx, kept aligned.
3. Rust cores: `packages/gx-core` (sidebar), `gx-chat-core` (chat), `gx-protocol`, `settings-catalog`.
4. Renderers (`native_chat/`, `native_sidebar/` and others in `apps/desktop/src/app/`): layout and input only. `apps/gpui-web` compiles the same files for agents' testing: don't port a feature there to make it complete, and mark web branches with `cfg(ghostex_web)`, never `target_arch` or `target_family`.
5. Host glue (`gx_chat/`, `gx_store/`): platform I/O only.

## What the user decided

- A visible desktop change lands on the phone in the same piece of work where it makes sense, without asking (2026-12-07). Every chat change lands in both chats (2026-09-26).
- `CDXC:<Area>` comments in the code hold the reasons and the user's decisions. Read an area's before you change its behaviour (`rg 'CDXC:<Area>'`). If your task goes against a `DECISION`, stop, quote it and ask which wins; never delete or weaken one without that. Give each explicit product or UX decision of the user one such comment.
