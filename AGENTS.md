# Rules for Agents working in this Repository

Keep this file under 16,000 bytes. Agents cut a long one from the end: Antigravity after 24,000 bytes, Codex after 32,768. `cargo xtask typecheck` fails above the limit. Only what every thread needs goes here, most important first; a rule for one area goes in that area's `ai/` file. `docs/` is gitignored and never holds agent rules.

## Read the file for your job first

The rules for these areas are only in these files, not here. Open the file first; it binds like this one.

- `ai/ui-rules.md`: before you add or change anything a user sees (layout, menus, controls, cards, any wording), or fix a click, drag, hover or focus
- `ai/chat.md`: before you change the chat, on any client
- `ai/phone-apps.md`: before you change the phone app, anything a phone calls, or anything visible on the desktop (the phone follows it)
- `ai/testing.md`: before you start a test server, test copy, browser or emulator, or read or add logs
- `ai/database-rules.md`: before you write a migration or change anything stored (settings, JSON, client storage)
- `ai/zmx-wire-generation.md`: before you edit `.dependencies/zmx/` or `.dependencies/wmx/` or a `ZMX_…` sequence anywhere (a wrong step ends every live session)
- `ai/agent-skills.md`: before you edit `skills/**` (a push reaches every installed Ghostex) or what Ghostex tells its agents
- `ai/security-tokens-and-approvals.md`: before you touch pairing, sign-in, Collab, the security log or a route that lets someone in
- `ai/computer-mesh.md`: before you touch connected computers
- `ai/cdxc-comments.md`: before you write a `CDXC:` comment
- `ai/building-and-starting.md`: before you set up a worktree, add or change a dev command, build or start script, mount a DMG or copy an app bundle, judge speed, rebuild as a coordinator, or when kache is missing
- `ai/formatting-and-file-size.md`: before you commit or push
- `ai/ghostex-help-upkeep.md`: before you finish something a customer could ask about, or a setting, default or hotkey
- `ai/repository-map.md`: when you look for code, add a TypeScript import, or work on extensions, desktop web pages or prompt search
- `ai/chat-send-debugging.md`: when a chat message did not send
- `ai/ux-mockups.md`: before you make a UX mockup

## Never lose other agents' work

Several agents and the user work in this folder at once. Files changing around your code is normal. Every uncommitted change you did not make is protected user work.

- Re-read a file before you edit it if you read it a while ago, and make a targeted edit. Never write back a whole file from an older copy: it erases what others did in between, and git can't bring it back.
- Never run `git checkout`, `git restore`, `git stash` or `git reset` on a path with hunks you did not write. Leave changes you can't attribute alone and mention them.
- When you commit, never drop someone's pending hunks: include the file's whole diff, or split by hunk and check with `git status` and `git diff` that every excluded hunk is still there.
- This folder stays on `main` unless the user asks; work on another branch goes in its own git worktree (user decision 2026-12-24). Never run `git submodule deinit` in a worktree.
- Before anything destructive (`git reset --hard`, `git clean`, `git restore .`, `rm -rf`, deleting untracked files): show the user the exact files, say which are tracked, confirm they are yours, and get a clear yes. "Revert your changes" means only the hunks you wrote.
- After a verified fix, commit it when asked, or say it should be committed soon.
- A stale git lock: delete it and continue without asking.

## The user's own app, server and logins

- Never run `cargo xtask start`, or anything else that opens, restarts or replaces the user's Ghostex, unless they ask. Permission to look at Ghostex covers only the copy already running. None running: ask. Several: find the rebuilt or chosen one by its process and window, and ask when unclear.
- Test UI in the web build in the background, not in the user's app (user decision 2026-10-27). Needing the real app is a question for your report.
- Test server changes on a throwaway server (`cargo xtask test-server start --name <n>`), never the user's real one (user decision 2026-11-06). `cargo xtask start-server` only when they mention rebuilding their main app.
- Tests never touch the user's real logins or home files (user rule, 2026-11-27): never use `--real-home` without their say-so.
- Never click or type in the foreground on the user's desktop.
- Stop only processes you started, by pid. Never `pkill` or `killall` by a name or pattern: on 2026-11-25 one ended 17 agents' terminals.
- Never run `cswap` for Claude without `--share-history`: that account's live chats go empty.
- On Linux start a test app, emulator or browser with `tooling/test-slot app|emulator|browser <command>` and other heavy work with `tooling/agent-run.sh <command>`, never the user's own app. Stop a test as soon as you are done.
- Remove or put back what you created or changed in the user's real Ghostex to test, and list it in your report (user decision 2026-10-25).
- Never install a build into `/Applications` by hand.

## People who already use Ghostex

- Never break a phone app people already have: 11.2.1 and later keep connecting and working (user decision 2026-11-10).
- A database migration only adds, so people can go back a version (user decision 2026-11-17).
- A changed `WIRE_GENERATION` ends every live session at the next start. Never bump it for an addition.
- Never push a half-finished skill.

## Where a change belongs

Fix the place where the wrong decision is made, not where the symptom shows. Would the web build, the phone, the `ghostex` CLI or a remote computer hit the same problem? Then it does not belong in one app's UI. Stop at the first layer that can own it, and say why in your report if you went higher (`ai/where-to-fix.md`):

1. gxserver (`server/src/`, Rust): everything about an agent session, git, settings, CLI verbs.
2. Session daemons: zmx and wmx, kept aligned.
3. Rust cores: `packages/gx-core` (sidebar), `gx-chat-core` (chat), `gx-protocol`, `settings-catalog`.
4. Renderers in `apps/desktop/src/app/` (`native_chat/`, `native_sidebar/`, …): layout and input only. `apps/gpui-web` compiles the same files: web branches use `cfg(ghostex_web)`, never `target_arch` or `target_family`.
5. Host glue (`gx_chat/`, `gx_store/`): platform I/O only.

Never add a fallback where the behaviour itself should be corrected. Never add a JavaScript engine to the desktop app.

## The user's standing decisions

- The phone follows the desktop: a visible desktop change lands on the phone in the same piece of work where it makes sense, without asking; ask only when unclear (2026-12-07). Every chat change lands in both chats (2026-09-26).
- The web build is for agents' testing, not a product: don't port a feature there to make it complete (2026-12-25).
- OpenCode 2 only: no OpenCode 1 plugin, version check or fallback (2026-10-17). New users get the native chat, never the terminal-based one, which is being phased out (2026-11-24).
- `CDXC:<Area>` comments hold the reasons and the user's decisions. Read an area's before you change its behaviour (`rg 'CDXC:<Area>'`). If your task goes against a `DECISION`, stop, quote it and ask which wins; never delete or weaken one without that. Give each explicit product or UX decision of the user one such comment; never describe what code does.

## Working rules

- Don't write tests unless the user explicitly asks for them.
- Tell the user what looks wrong, even outside your task, under Suggestions with where it is and a one-line fix (user decision 2026-11-21). Don't fix it unless it's tiny and in scope.
- In your report, link every HTML, Markdown or image file you made or changed as `[label](absolute path)`, never as a bare path or URL.
- Project words are in `TERMS.md`; update it when the user names or renames one.
- Run cargo from inside `apps/desktop/`, `apps/gpui-web/` or `server/`, never with `--manifest-path` from the root: each pins its toolchain and uses kache. Other commands are `cargo xtask <command>` from the root (`cargo xtask help`).
- Search the smallest folder of ours first, with `-g '!.dependencies/**'` and without build output. `.dependencies/` is code from outside, including what we edit there.

## Before you commit or push

- Format what you changed: `bun tooling/format/format-edited-file.mjs <files>`. `cargo xtask typecheck` fails on unformatted files; `apps/desktop/sidebar/` and `views/` also need `cargo xtask desktop-typecheck`.
- If `ghostex sessions` shows another session `running` in this folder: no `cargo xtask format`, no file splits, and commit only your paths.
- New code goes in the file that owns the concern, never in `mod.rs` or `index.ts`. Split a file you touched that passed about 1,500 lines, moving code byte for byte, when nobody else is running here (`terminal_element.rs` stays whole).
- A feature a customer could ask about updates `server/src/ghostex_cli/guide/features.md` in the same commit, and its page on ghostex.dev in the same piece of work.
