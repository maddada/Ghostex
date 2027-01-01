# Testing: throwaway servers, the web build, the user's own app, logs

Read this before you start a test server, open a window, drive a page, test a chat or sidebar change, or read or add logs.

## Which way to test

1. Chat, sidebar, board and dialogs: the web build in a browser, in the background.
2. Server behaviour: a throwaway server from `cargo xtask test-server`.
3. Something only a native window shows: a separate test copy on an isolated display.
4. The user's own app: only when they allowed it for that test. User (2026-10-27): "they shouldn't default to using my real app when they don't need it. they can ask to use the real app if they need it and gpui web testing isn't enough".

Never click or type in the foreground on the user's desktop: it steals their focus and keystrokes.

## The web build

- **It is for agents' testing, not a product** (user decision 2026-12-25: "it's not really about fully compat and users never actually use the web version"). Keep what it shows similar to the desktop and share its files. Leave out what needs a large port, hide a control that can do nothing there, and don't treat a missing feature as a bug. The user chose no regular comparison with the desktop before releases. What differs: "Known gaps" in `apps/gpui-web/README.md`.
- **Run it:** `cargo xtask web-build`, then `ghostex web --dist-dir "$PWD/apps/gpui-web/www/dist" --no-open` (port 4173), or `cargo xtask web-dev` for the dev server on 4174. Open `http://localhost:4173/?session=<projectId>:<sessionId>#bootstrap=<key>`; `ghostex web` prints the key.
- It runs the desktop's own chat, sidebar, terminal and store files, so a fix in one of them is proven there. What a page can't do (Finder, panes, web pages in dialogs, remote tunnels) answers with a toast. If a desktop change broke its build, add the missing symlink or stand-in as its README says.
- Web branches in shared files use `cfg(ghostex_web)`, never `target_arch = "wasm32"` or `target_family = "wasm"`, so `cargo xtask web-test` can run here. A desktop-only macOS branch is `all(target_os = "macos", not(ghostex_web))`.
- **Drive it:** `node shot.mjs out.png --url … --click x,y --type …` clicks, scrolls and takes pictures without a window; the `cua-driver` browser tools work too (`input_route: "dom_event"`). Both are described in the README. A fresh profile starts with empty client storage, so test a reload inside one run.
- **A test agent:** `ghostex create-agent` (without `--defer-start`), `ghostex send-session-chat-message`, `ghostex answer-session-chat-prompt`; read its terminal with `ghostex read-text <selector>`.

## Throwaway gxserver

Test against `cargo xtask test-server`, never the user's real server, and don't build one by hand (user decision 2026-11-06). `cargo xtask test-server` without a command explains start, network, stop and remove.

- **Every Bash call starts with** `source ~/.local/share/agent-work/Ghostex/test-servers/<name>/env.sh && …`. Never `source <(…)`: on macOS that silently leaves you on the real server. Check that `command -v ghostex` names the test server's `gxserver/bin/` before anything that asks for an approval or changes security.
- **`remove <name>` when you are done.** It closes its sessions and deletes its folders.
- **Its agents get no logins** (user rule 2026-11-27: test copies and test servers never touch the user's real agent logins or home files). Test replies on a fixture. The one exception is the release smoke (user decision 2026-12-08; `smoke-test.md` in the release skill). Never use `--real-home` without the user's say-so.
- **Its own HOME does not cover** the ssh and gpg agents, `systemctl --user`, toolchain folders such as `CARGO_HOME`, the iCloud Keychain, and anything named by its real path, such as project folders you add. On macOS an API key can still come in through `/etc/zshenv`, an inherited `ZDOTDIR` or `launchctl setenv`: check before you start an agent there.
- **It leaves the user's desktop alone.** The server and `env.sh` carry no display and no sound, and `xdg-open`, `$BROWSER`, `notify-send` and the like only write what they were asked to open into `opened.log` in the server's folder: read a sign-in address there and follow it with `curl` or a headless browser. The server refuses to lock the screen, ask for the computer's password, turn on SSH access or replace Hex on a Mac, and a test copy of the app keeps no computer awake. A test with its own display names it: `test-server start --display :150` (from `:10` up), and pages open there; Remote screen on a test server needs that too. For sound in what you start yourself, set `PULSE_SERVER` to a sound server of your own after `env.sh`. Not covered: on macOS the app's own links and folders, its sounds, a plain `open` in a session and Remote screen; programs you start by full path; notifications with `--real-home`. A server started before this change keeps the old way until you `stop` and `start` it.
- **A test copy of the app** starts with the server's env lines. They include `GHOSTEX_OWNER_KEYS_STORE=file`, which keeps it away from the real key store; never set that for the user's own app.
- **Never give a test server the default zmx socket folder or the real server's id.** The start refuses both; on 2026-11-06 one that had them ended every real session.
- `test-server` runs on macOS and Linux. A Windows test copy on the WSL backend also sets `GHOSTEX_WSL_HOME=/tmp/gxts-<name>` (a Linux path) and `GHOSTEX_GXSERVER_DEV_PORT` to a port in 58900-58999.

**The installed Mac app's server:** `cargo xtask start-server` swaps only gxserver in `/Applications/Ghostex.app`; the window and sessions keep running. Use it only when the user mentions rebuilding their main app, and then without asking first (user decision 2026-12-24). It refuses when zmx changed. Say in your report whether you proved a fix there or on a test server.

## Test copies, windows and processes

- **Heavy work gives way to the user's Ghostex:** on Linux start a test app, emulator, browser, or a local build, type check or test run with `tooling/test-slot app|emulator|browser|build <command>`, anything else heavy with `tooling/agent-run.sh <command>`. `test-server start`, `shot.mjs`, `webdrive-chrome.sh` and `phone-smoke.sh` do it by themselves. Never start the user's own app this way. Stop a test as soon as you have your proof: the next one waits for its turn.
- **`test-slot` may wait, sometimes long.** It starts something new only while enough memory is really free, and one Android emulator at a time for all threads (since 2026-12-28, after the user's computer ran out of memory twice in one night). Start it in the background without a short timeout, and never a second time while it waits. `tooling/test-slot status` says who runs, who waits and why. Where a computer runs `agent-guard`, a test app or emulator nobody used for 10 minutes is ended after one message to its thread; `tooling/test-slot keep <pid>` prevents that. `tooling/test-slot --help` has the limits, how a coordinator lets one test go first, and how to share something only one session can use.
- **Stop only processes you started, by pid.** Keep the pid when you start one, or find it by your own port (`lsof -ti tcp:<port> -sTCP:LISTEN`). A name or pattern also matches the user's sessions and the real server.
- **Put everything back** that you created or changed in the user's real Ghostex to test (sessions, links, pins, settings, board items), and list it in your report (user decision 2026-10-25).
- **Permission to look at or use Ghostex covers only the copy already running.** Don't start, restart or open another one to find or attach to it. None running: ask. More than one: find the rebuilt or chosen one by its process and window, and ask when unclear.
- **Test copies stay out of `/Applications` and Finder's Open With:** read `ai/building-and-starting.md` before you mount a DMG or start a copied bundle on a Mac.
- **Pictures of the Mac app** come from `swift tooling/mac-app-picture.swift <pid> <out.png>`, on a test display or a Mac the user has left. A tool that captures one window leaves out what is behind Glass, so dark dialogs come out grey. Linux needs none of this.

## Logs

- A routine disk log belongs to a **Diagnostic logs** area (`DIAGNOSTIC_LOGGING_SCENARIOS` in `packages/settings-catalog/src/data/diagnostic_logging.rs`) and writes only while Show debug UI controls and that area are on. Use the closest area, add one only when none fits, delete one with its last writer. Errors, crashes and important warnings always log.
- For a repro: note the current settings, turn on the fewest areas for the shortest time, reproduce it yourself when you may, then restore exactly what you found, also when you give up.
