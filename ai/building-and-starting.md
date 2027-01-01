# Building and starting: commands, `start`, `rebuild`

Read this before you change a dev command, the start or build scripts, install or copy an app bundle, judge speed, or run a coordinator rebuild. Measurements and rejected alternatives: `ai/local-start-performance.md`.

## Commands and worktrees

- **`cargo xtask setup-worktree` once in a fresh worktree** (Windows: `cargo xtask setup-windows`), before `start`, `web-build` or `test-server`: it fetches the build libraries at their pins, the caches and the packages, and builds zmx. `--with apps/mobile/app` adds the phone app.
- **Never `git submodule deinit`:** worktrees share `.git/config`, so it unregisters the main checkout's libraries too.
- **Library pins never go back by accident.** Any `cargo xtask` command gives a worktree git hooks that move its libraries (`.dependencies`, `apps/mobile/app`) to their pins after a merge and keep an older pin out of a commit; a library with work of its own is only named. A pull request that takes one back fails its checks unless the description says `Older on purpose: <path>`.
- **New dev commands go in `tooling/xtask/`**, not in `package.json`, which keeps only the release scripts and `bun run start` (user decision 2026-10-02).
- **Two TypeScript checks:** `cargo xtask typecheck`, and `cargo xtask desktop-typecheck` for `apps/desktop/sidebar/` and `apps/desktop/views/`. Only the second one covers `sidebar/`.
- **Run cargo inside the crate's folder**, never with `--manifest-path` from the root: only there does it read the pinned toolchain and the kache setting. Bump `apps/desktop/rust-toolchain.toml` and `server/rust-toolchain.toml` together.
- **kache is missing** (`could not execute process 'kache'`): install it (`brew install kunobi-ninja/kunobi/kache`, on Arch `yay -S kache-bin`, then `kache init`). Never delete the config. More: CONTRIBUTING.md, "Building from source".

## `cargo xtask start` is a fast dev build, not a release build

A small edit rebuilds and relaunches in about 10 seconds on macOS and 20 on Linux. Its shortcuts are deliberate; don't "fix" them.

- **Never judge speed from it** (scrolling, frame times, CPU, startup). Rebuild with `cargo xtask start --optimized` first and say which build you measured: `ghostex-gpui`, `gxserver` and `gxserver-core` compile without optimization in a plain start. A crate split out of one of them is added in `apps/desktop/local-start/` and `server/local-start/`.
- **code-server is not in the bundle**, only a pointer to its folder. Don't put it back.
- **Files are copied only when they changed**, so signatures are reused: in `build-macos-app.sh` use `stage_file_if_changed` and `stage_tree_if_changed`, never `rm -rf` and `cp`.
- **A running gxserver is kept** when its build is unchanged.
- **New work on the start path** goes behind a content-hash stamp (`build-cache.sh`), so an unchanged start stays under 10 seconds. Measure before and after with `--build-only`.
- **`cargo xtask build` and releases build the app's own crate for size** (`apps/desktop/release-size.toml`), which `--optimized` doesn't. Measure code that runs for every terminal cell or every chat change with that file before it lands.
- Release packaging never sets `GHOSTEX_LOCAL_START` or `--local-start`.

## App bundles on a Mac

- **`cargo xtask start` is the only way into `/Applications`.** Never install a build there by hand. When macOS App Management blocks it, tell the user to turn that on for Ghostex or their terminal, and stop there.
- **Test copies stay out of Finder's Open With** (user, 2026-11-30: "we shouldn't add multiple ghostex there!"): none in `/Applications` or `~/Applications`, never set `GHOSTEX_GPUI_OPEN_WITH_CLAIMS` for one, and never copy a bundle a plain start staged to run it elsewhere.
- **Before you detach a DMG or delete a copy you launched**, unregister it: `/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -u <its .app path>`. Never reset the LaunchServices database.
- **Test copies stay out of System Settings › Notifications.** Give each its own `GHOSTEX_GPUI_BUNDLE_ID`, never `com.madda.ghostex.host` or `com.madda.ghostex.gpui`; it then leaves macOS notifications alone, unless `GHOSTEX_TEST_COPY_NOTIFICATIONS=1` is set to test them. Unregister an old app kept as a way back right after moving it aside: its files stay and it still works.

## `cargo up`: the user's one command

Gets the newest `main`, builds it and installs it (`tooling/xtask/src/up.rs`; what it does and keeps: CONTRIBUTING.md, "Building from source"). The build and the install are the start's own, so a change to them belongs in `start/`, never in `up/`.

- **It never stashes, resets or cleans,** and deletes only what it made itself (`up/store.rs`). A new kind of file it keeps needs a fixed number there.
- **It works apart from its terminal** and writes to `<state>/cargo-up/run/`: `log.txt` for the user, `build.log` with everything.
- **To try it, never on the user's app:** `--build-only` in a clone of your own, and an install only where `/opt/ghostex` and the home folder are copies.

## `cargo xtask rebuild`: the coordinator's unattended start

A coordinator runs it in the background from its own shell, not with a thread, in the checkout of `main` the app is always built from, never in a branch's worktree: it installs what that checkout holds, and a fresh one builds from cold. It writes a numbered log, retries kache's known flake once, checks gxserver's health a minute after the start, and prints a short summary.

- **It builds committed code only** and lists the files that stop it. `--wait[=<minutes>]` waits for them; `--allow-dirty` builds them anyway. `--dry-run` shows everything without building.
- **Exit codes:** 2 uncommitted files, 3 this shell can't sign (macOS) or can't build or open the app (Linux), 4 unhealthy after the start, otherwise the start's own. For 3 it says where to run it instead.
- **Linux:** it installs over `/opt/ghostex`, which the user must own. Without `cargo` on PATH run `~/.cargo/bin/cargo xtask rebuild`.
