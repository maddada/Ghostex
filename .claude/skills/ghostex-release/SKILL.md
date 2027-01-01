---
name: ghostex-release
description: >-
  Release Ghostex: bump the version, write the CHANGELOG section, dispatch the
  "Release Ghostex" GitHub Actions workflow, watch it, recover failed
  platforms, verify the live release and announce it in Discord. Use when the user says "release new
  minor", "release new patch", "release new major", "cut a release", "ship
  10.x", "publish a new version", or asks to rebuild/re-publish one platform
  of an existing release. Also use it for a phone-only change that should
  reach phones over the air without a release ("ship the phone fix OTA",
  "OTA-only release", "push the mobile fix over the air").
---

# Ghostex release

Reconstructed on 2026-10-03 from releases 10.7.0 through 10.9.1 (git history,
Actions runs 36878765363, 36885477559 and 37026371059, and the tooling). Items
marked **(unverified)** were inferred and not confirmed from that evidence.

## What a release is

1. One local commit, `chore: prepare X.Y.Z`, changing exactly two files:
   `package.json` `"version"` and a new `CHANGELOG.md` section. Nothing else is
   bumped by hand: the Cargo crates stay `0.1.0`, the mobile submodule is
   untouched, and the appcast is written by CI.
2. `bun run release:actions -- X.Y.Z` dispatches `.github/workflows/release-gpui.yml`
   on `main`. Every build, signing, notarization and publish step runs on
   GitHub runners (macOS DMG + notarization + Sparkle, Linux deb/rpm/tar/AppImage,
   Windows x64/arm64 Velopack, Android APK, Linux ARM64
   deb/rpm/tar/AppImage on `ubuntu-24.04-arm`, gxserver Linux and WSL runtimes).
3. Each platform has its own publish stage. The first stage to finish creates
   tag `vX.Y.Z` (at the dispatched commit) and the GitHub release. Its body
   opens with a download block of at most 3 lines (macOS + Windows, Linux,
   Android + iOS TestFlight) between `<!-- ghostex-downloads:start/end -->`
   markers, then the CHANGELOG section. Later stages amend the release and
   regenerate that block from the live assets. A failed platform does not hold
   back the others. GitHub's **Latest** mark comes last: the stage that completes
   the desktop (macOS, Windows and Linux, both architectures) sets it. Until then
   `releases/latest` stays on the previous version.
4. The macOS stage pushes `chore: release X.Y.Z` (author `github-actions[bot]`,
   changes `appcast.xml` only) to `main`. Releases do not touch Homebrew:
   Homebrew's autobump bot (BrewTestBot) opens the official
   Homebrew/homebrew-cask PR `ghostex X.Y.Z` itself about 30 minutes later, and
   our own PR is opt-in. Ghostex left the personal `maddada/homebrew-tap`
   (user decision 2026-10-16), so releases no longer push it.

### Who runs it, and where

Since 2026-12-05 Ghostex has **one PM** (user decision Q551): **Arch PM** on
m7-arch (Linux, `/home/madda/dev/ghostex`) runs releases and starts threads on
the other computers itself (`ghostex coordinator start-thread --computer
<id>`, e.g. the Mac's smoke test in step 3a). The Mac and Windows computers no
longer run their own coordinators. Three computers push to the same `main`:

- **m7-arch** (Linux, `/home/madda/dev/ghostex`): where Arch PM runs.
- **The MacBook** (macOS, `/Users/madda/dev/_active/Ghostex`).
- **M7-DESKTOP** (Windows, `C:\dev\Ghostex`). It is often off for days.

The user's rule for each computer (Settings > Coordinators > Where threads run)
applies to every thread. A computer set to Never still takes one kind: a thread
that installs a published Ghostex release there, when the user asked for all
their computers. Start that one with `--install-release`, and give it no other
work.

Their uncommitted or unpushed work must be in the release (user, 2026-11-15:
"I don't want you to push a release and miss including things from the other
machines"), so step 2 checks them with `ghostex project status`.

Nothing needs a Mac to **ship**: signing, notarization and publishing use
repository secrets on GitHub's runners, and the dispatch only needs `git`,
`gh` (authenticated as `maddada`), `node` and `bun`. On the Mac every local
check runs (`release:preflight`, `release:test`, `release:verify`).

If a release is ever dispatched from Windows instead, the local checks that
need macOS are **optional** and skipped there:

- `bun run release:preflight` probes the codesigning identity and `notarytool`.
  Don't run it on Windows; the dispatcher already runs the gates that matter.
- `bun run release:verify` has DMG checks (`hdiutil`, `codesign`) and Homebrew
  checks. On Windows, pass `--skip-dmg --skip-brew --skip-repo` (step 8).
- `bun run release:test` has 14 tests that cannot pass on Windows: 10 in
  `verify-code-server-archive.test.mjs` and the 4 "rolls back a WSL Source
  install failure" tests in `release-macos-code-server-workflow.test.mjs`. Their
  fixtures need POSIX execute bits and symlinks, which Git Bash on NTFS can't
  make. The dispatcher runs the whole suite and stops on any failure, so on
  Windows run `bun run release:test` yourself first. If exactly those 14 fail
  and nothing else does, dispatch with `--skip-local-tests`. The remote `gates`
  job (macos-15) still runs the full suite before any publish stage. Any other
  failure is real: fix it before dispatching.

`release-preflight-fast.mjs` and `release-final-verify.mjs` resolve the repo
root with `new URL(...).pathname` (`/C:/...` on Windows), so even skipped they
may fail on Windows (unverified). If `release:verify` cannot start, verify with
the `gh` checks in step 8 instead.

### Phone-only changes: an OTA-only release

When everything to ship is phone JavaScript (`apps/mobile/app`, React Native
screens, copy, logic) and nothing on the desktop, gxserver or the CLI changed
that users need, don't cut a release. `bun run release:ota` publishes main's
phone JavaScript over the air to the apps phones already have, for Android
(the direct download and the Google Play app) and iOS on the production channel, and does nothing else: no desktop builds, no
Sparkle appcast, no version bump, no CHANGELOG section, no tag and no GitHub
release (user decision 2026-10-28, after 10.38.1 was cut as a full release
only to get a phone JavaScript fix out).

1. Commit and push the phone change (submodule first, then the pointer in the
   main repo, as in step 2). The dispatcher has `release:actions`' checks: `gh`
   auth, a clean tree, `HEAD == origin/main` (on `main`, a worktree branch or a
   detached HEAD), and `apps/mobile/app` checked out at the commit main records.
2. `bun run release:ota -- --dry-run` prints what would publish: the main and
   phone commits, the version (the newest GitHub release, so phones read it as
   "that release plus a fix"), each platform's runtime version and what
   ota.ghostex.dev serves it now, and the phone commits since the last update.
   It reports source problems as "a real run would refuse" and dispatches
   nothing. Read the printed "What's new": phones show exactly those lines. When
   one reads like a commit rather than customer words, write your own with
   `--whats-new "One line a phone user understands"` (same flag on the real run).
3. `bun run release:ota` runs `release:test`, checks the OTA secrets exist and
   dispatches `.github/workflows/release-mobile-ota.yml` with the checked commit.
   Watch it with `gh run watch`. The run refuses if main moved since the
   dispatch. Options: `--platform android|android-play|ios` (`android` is both
   Android apps, `android-play` only the Google Play one), `--force`
   (publish although nothing changed in the phone app), `--skip-local-tests`.
4. Verify with `curl https://ota.ghostex.dev/v1/status/production/<platform>/<runtime>`:
   its `createdAt` is the run's. Check three runtimes: the iPhone's, the direct
   download's, and Google Play's (`playRuntime` in
   `tooling/release-mobile/play-store/production.json`, platform `android`).
   Phones take it at their next launch or
   foreground check; Settings › Updates shows it.
5. Tell the coordinator's work items: `ghostex coordinator item delivered ota`
   (add `--coordinator <ref>` from a thread). It lists the items that waited on
   the next phone update; check each one's phone commit is in what you
   published and finish it (`item done`).
6. If the update changes something people see on their phone, announce it
   in Discord #announcements (step 9); a fix nobody notices needs no post.

It **refuses** when a platform's runtime version has no installed app, which
means the phone's native side changed since the last app build (Kotlin,
Swift, config plugins, native dependencies, the tailcat bridge; the full list
is `apps/mobile/app/scripts/ota-runtime-version.js`). The Rust chat core is
not native: it rides in the update as WebAssembly, so a core-only change
ships with `release:ota`.
An update can't carry native code, so that change needs a full release
(`release:actions`). The refusal lists the native files changed since the
newest release tag. Google Play has its own rule: its phones get the update only
while `playRuntime` in `production.json` is this checkout's Play runtime.
Otherwise the others still get theirs and the plan warns "Google Play phones get
NO update": send a new Play version (step 8, "Google Play") or, if it is already
there, commit its runtime. A runtime that was rolled back (`ota-publish.mjs
rollback-to-embedded`) is still live: an OTA-only release replaces the rollback
and says so.

**Move the phone update card.** After a full release with a new phone runtime,
once that release's apps are live in the App Store and as the Android download,
set `IPHONE_UPDATES_SINCE` and `ANDROID_UPDATES_SINCE` in
`apps/desktop/src/app/native_sidebar/phone_card.rs` to that release (only the
platform whose runtime changed), and the version in the "From a phone" part of
`server/src/ghostex_cli/guide/features.md`. It ships with the next computer
release: the "Update Ghostex on your phone" card then reaches everyone whose
app gets no more over-the-air updates.

The workflow's `dry_run` input (Actions UI only) exports, checks and signs but
uploads nothing. Publishing goes through
`.github/workflows/release-mobile-ota-publish.yml`, which the full release's
`publish_ota` job uses too, one publish at a time. Rollback, `republish` and
`history` stay `ota-publish.mjs` verbs (`tooling/release-mobile/ota-server/README.md`).

## Procedure

### 1. Pick the version

Read `package.json` `"version"` and the latest tag
(`git tag --sort=-creatordate | head -3`; `gh release list --repo maddada/Ghostex --limit 3`).

- **minor**: `X.Y+1.0` (normal feature release; 10.7.0, 10.8.0, 10.9.0).
- **patch**: `X.Y.Z+1` (10.8.1, 10.9.1). Always +1 unless the user names a
  version.
- **major**: `X+1.0.0`.

A version whose tag already exists is refused by the dispatcher (except the
recovery flows in step 6), so a broken published release is fixed by a new
version, never by re-tagging.

### 2. Commit and push everything, and fix the release point

The dispatcher refuses unless `git status --porcelain --untracked-files=all`
is empty **and** `HEAD == origin/main`. The checkout may be `main`, a worktree
branch or a detached HEAD, as long as it is exactly origin/main, so a thread
can dispatch from its own worktree while the user's folder holds `main`. The
coordinator meets this by
committing and pushing all pending work first, not by waiting for an empty
tree:

1. Check `ghostex agents` / `ghostex sessions`. Threads in this project should
   be settled, because a thread still editing will dirty the tree again.
2. **Check the other computers.** Run `ghostex project status` in the project
   folder. It reads this checkout and the same project on every connected
   computer (found by its origin, whatever the folder is called): uncommitted
   files, commits not on origin, stashes, and each submodule and worktree, and
   lists a computer that is offline as `not checked, offline, last seen ...`.
   - For every other computer with work in its row, start a thread there to
     find whose work it is and commit and push it:
     `ghostex coordinator start-thread --computer <id> --project-id <its
     project id> ...` (`ghostex projects --computer <id>` lists the ids). Name
     the files and commits the table shows. Wait for the report, run
     `ghostex project status` again, and go on only when that row is clean
     (stashes may stay if they are not release work).
   - An **offline** computer doesn't hold the release (user decision Q3297,
     2026-11-15): release without it, and say so in the report (step 10) with
     the last-seen time the table printed. Its work goes in the next release.
   - A row that says `needs a newer Ghostex on <computer>` can't be read until
     that computer runs a Ghostex released after 11.7.1. Start a thread
     there to run `git status` and
     `git log --branches --not --remotes` in its checkout and report, and say
     in the report that the computer was checked by hand.
3. Commit and push every sub-repo with pending work (`apps/mobile/app`,
   `.dependencies/zmx`, `.dependencies/wmx`, ...), each on its own branch as
   usual. Then commit their pointer bumps in Ghostex.
4. Commit all pending Ghostex work, formatted, leaving out nothing and changing
   nothing someone else wrote, then `git pull --rebase` and `git push origin main`.
   Other machines push to the same repo, so pull right before pushing.
5. Clear what remains in `git status --porcelain --untracked-files=all`:
   - ` M .dependencies/code-server` with an **unchanged** pointer (no `+` in
     `git submodule status .dependencies/code-server`) means untracked files
     inside it. On this machine that is the patch leftover
     `.dependencies/code-server/lib/vscode/build/gulpfile.reh.ts.orig`, and it
     blocks the dispatcher ("Release source is dirty"). Find what it is:
     `git -c safe.directory='*' -C .dependencies/code-server/lib/vscode status --porcelain --untracked-files=all`.
     The `-c safe.directory` is needed because the submodule is owned by
     Administrators. Delete `*.orig` / `*.rej` patch leftovers. Anything else
     inside a `.dependencies/` tree belongs to someone; stop and report it.
   - A `+` in `git submodule status` (pointer moved) is real work: commit it in
     step 3 or 4.
   - Don't hide entries with `submodule.<name>.ignore`, and don't stash or clean.
6. Write the CHANGELOG and bump the version (step 3). The pushed
   `chore: prepare X.Y.Z` commit is the **release point**: record its sha
   (`git rev-parse HEAD`) and dispatch from exactly that commit (step 4). If
   `origin/main` moves before the dispatch, the dispatcher refuses. Pull, push
   again, record the new sha, and dispatch.

Also:

- No pushes to `main` from any agent or machine until the run's `prepare` job
  passes (about 1 minute). 10.9.0's first rebuild died with
  `origin/main moved before preflight ... redispatch the release`. Later pushes
  are fine as long as they fast-forward.
- `gh auth status` is logged in as `maddada` (unverified which scopes are
  strictly needed beyond `repo` and `workflow`).
- `bun install` has been run (the dispatcher runs `bun run release:test` locally).

### 3. Write the CHANGELOG section and bump the version

Draft from the commits since the last tag:

```bash
node tooling/release-changelog-draft.mjs X.Y.Z            # draft + "omitted - confirm" list
node tooling/release-changelog-draft.mjs X.Y.Z --section-only
```

The draft is a starting point. Rewrite it by hand. Insert the section directly
under `## Unreleased`, which stays as an empty heading:

```markdown
## Unreleased

## X.Y.Z - YYYY-MM-DD

**Ghostex X.Y.Z is out.** One sentence listing the headline changes in product words.

### 📂 Files

- **Bold lead clause stating the change,** then the detail in plain words. Turn it off in Settings > Chat > <Row name>.

### 🩹 Fixes and polish

- **...**
```

The format is enforced (`validateMajorMinorReleaseNotes` in
`tooling/release-shared.mjs`, a user DECISION):

- an optional bold intro line, then `### <exactly one emoji> <theme>` headings
  that name **what changed** (`💬 Chat`, `🌐 Remote computers`, `📱 On the phone`,
  `🐧 Linux and Windows`, `🧭 Coordinators`, `🩹 Fixes and polish`). Never a
  category name (`New Features`, `Major`, `Minor`, `Stabilization`, `GPUI`), and
  never the same theme twice;
- every item is one physical `- ` line at column 0, with no nesting, no wrapping,
  and no empty group.

House style, from 10.7.0 through 10.9.1:

- Customer voice and product feature names, never file names, crates or internal
  mechanisms. Present tense ("Search highlights the words it found"). Say which
  platform when it is not all of them ("Windows: ...", "on the computer and the
  phone").
- Leave out refactors, splits, CI/release tooling, docs, tests and fixes to
  regressions that never shipped. Sign off every omission the draft lists.
- Credit outside contributors at the end of their item: `, thanks to @handle.`
- A patch that ships a previously failed platform says so in the intro ("brings
  10.9.0 to macOS"); a release that delivers a platform's missed features gets
  an item for it ("Linux gets everything from 10.7.0 in this release").
- Don't show the section to the user first: write it, commit it, and release.

A release with something new to show also gets `whats-new/X.Y.Z/` (pictures, one
sentence for each, up to five lines of summary), which the What's New window shows
after the update. `whats-new/README.md` has the format and the picture rules. It
has to be in before the tag: each build carries the words, and the app fetches the
pictures from the tag. A release with only fixes needs none; the window then shows
its changelog.

Before the prepare commit, make sure generated files are current and the
typecheck passes. Run it after the section is in `CHANGELOG.md`, never
before: its format check (oxfmt) wants a blank line after each `###` heading,
and 12.14.0's typecheck passed on Linux only because it ran before the section
was inserted, so the Mac smoke caught it instead. The remote `gates` job runs the same checks and blocks
every publish stage when they fail; builds still run and can be reused.
10.9.0 needed two extra commits regenerating
`packages/core-ui/styles/shadcn.generated.css` before it dispatched
(unverified that this is what blocked it).

```bash
cargo xtask build-sidebar-css                          # packages/core-ui/styles/shadcn.generated.css
node apps/mobile/app/scripts/generate-chat-agents.mjs  # apps/mobile/app/src/chat/session-chat-agents.generated.ts (mobile submodule)
cargo xtask typecheck                                  # also fails when the Ghostex Help generated files (server/src/ghostex_cli/guide/) are stale
```

Commit any real change the generators make, as in step 2 (the second one goes
in the mobile submodule, then its pointer bump in Ghostex). If the only diff
is line endings, it is a Windows artifact: restore that file and say so in the
report (unverified whether Windows output is byte-identical to macOS output).

Then set `"version": "X.Y.Z"` in `package.json`, and commit and push only
these two files (and `whats-new/X.Y.Z/`, when there is one). This commit is the release point:

```bash
git add package.json CHANGELOG.md whats-new
git commit -m "chore: prepare X.Y.Z" -m "Co-Authored-By: <the attribution line from your instructions>"
git pull --rebase && git push origin main
git rev-parse HEAD        # record: the release point
```

### 3a. Smoke test on macOS before dispatch

Before `release:actions` runs for real, the release commit gets a smoke test on
the user's Mac (user decision 2026-11-17, Q3734 to Q3736). A thread runs
`cargo xtask typecheck` and `cargo check --locked --all-targets` in
`apps/desktop` on the release point (so formatting, generated files and the
app's other bins and tests are settled before the smoke, not after it; 11.13.0
lost about 50 minutes to a `native-modal-demo` error only CI's all-targets
check found), rebuilds the app from it
with `cargo xtask rebuild`, then runs every step itself: `scripts/smoke.sh`
does the CLI half (sessions, messages, reply waits, the crash baseline, the
5.3 page, the defaults after a model pick, the clean-up) and the thread does
the GUI presses with the `cua-driver` skill. The steps: any current crash
checks (none since 11.12.0), threads and coordinators with the latest Claude
and Codex, a terminal command, a browser search, typing in fields, an inline
page and the chat box, the Settings pages an extension hides (5.5: Shared
Chats and Default Apps are hidden on a fresh home by design, so a release's
smoke brief never lists them among the pages Settings shows), a model change
on both, and (once their text lands) a phone step and a Windows and Linux
pass. **On m7-arch, `scripts/linux/screens-check.py` is required for every
release** (step 8.1, user decision 2026-12-29): it runs the built Linux app on
hidden Hyprland and KDE desktops with two screens and stops the release when a
Live page or Settings opens out of sight. On a test server, Claude runs on one of the user's saved cswap accounts
through `scripts/cswap-bridge.sh` (user decision 2026-12-08). It may restart the app itself. A
crash or a typing failure **stops** the release (fix, rebuild, run every step
again); every other failed step is a **warning** in the report, and a warning
does not stop the dispatch. Crash checks stay for three releases. It takes
about 10 minutes after the build.

The runbook, with every command, pass check, stop or warn call, the report format
and the three-release rule, is [smoke-test.md](smoke-test.md). Put its verdict
line in step 10's report. Update its list in a separate commit after the release,
never in the prepare commit. The `--dry-run` below needs no smoke test; the real
dispatch does.

### 4. Dispatch

```bash
bun run release:actions -- X.Y.Z --dry-run   # validates, prints the plan and the dispatch inputs, dispatches nothing
bun run release:actions -- X.Y.Z             # real dispatch; prints the run URL
```

`release:actions` already passes `start`. Before dispatching it checks
everything in step 2, verifies the GPUI reference contract and the Ghostty Zig
pin, runs `bun run release:test` (about 11 seconds), checks the repository
secrets, and previews the change-aware plan (build, reuse or skip per product).
A normal release (10.9.1) uses **no flags**: every platform is in scope,
Sparkle is on, and Windows signing is `auto`. **Windows releases are signed
with the user's Certum certificate** (user decision 2026-11-10, "windows has
to be signed release please!", from 11.3.0): `auto` signs with Certum whenever
the `CERTUM_SIMPLYSIGN_EMAIL` and `CERTUM_SIMPLYSIGN_TOTP` secrets exist, and
the dispatch must print exactly
`Windows signing: enabled (Certum): the Certum SimplySign secrets are configured`.
If it prints anything else (`Windows signing: disabled: <reason>`, or
`enabled (SignPath)`), the Certum secrets are missing: stop, don't dispatch,
and tell the user (`gh secret list -R maddada/Ghostex` shows the names;
`docs/code-signing.md` says how to set them). A Windows job asked to sign
never ships unsigned: without a signer the release's preflight and the job
fail, a failed SimplySign login fails the job, and the job's last packaging
step checks every program in the package and the installer.
`--windows-signing off` ships Windows unsigned; use it only on the user's
explicit instruction. (Without Certum, `auto` falls back to SignPath only when
`SIGNPATH_SIGNING_POLICY_SLUG` is `release-signing`.)

Scope flags, only on the user's instruction: `--skip-macos --skip-sparkle`,
`--skip-linux` (both architectures), `--skip-linux-x64`, `--skip-linux-arm64`, `--skip-linux-appimage`, `--skip-linux-appimage-arm64`,
`--skip-windows`, `--skip-android`, `--only-macos`, `--only-linux-arm64`
(implies `--skip-sparkle`), `--prerelease` (needs `--skip-sparkle`),
`--force-all` or `--force a,b` (rebuild even when the inputs are unchanged).

`--build-only` builds and uploads Actions artifacts and publishes nothing: no
tag, no release, no component upload, no attestation (every publish stage is
skipped and the Linux job seals CEF without uploading it). It covers the Linux
packages and gxserver runtimes only, allows an existing tag, and runs in its own
concurrency group, so it never queues behind a real release. Example:
`bun run release:actions -- X.Y.Z --only-linux-arm64 --build-only`. A tester serves
the `release-linux-cef-component-arm64` artifact through
`GHOSTEX_ON_DEMAND_BASE_URL` (`<base>/<downloadTag>/<asset>`), because the CEF
asset is not on the components repository until a real run publishes it.

`--hold-publish` is for a release somebody has to look at before anybody gets it. The run builds,
signs and notarizes everything as usual and uploads the app's on-demand components, then every
publish stage is skipped: no tag, no release, no Sparkle entry on main, no store, no AUR. Each
platform's artifact is there as soon as its own build ends, so the Mac can be looked at while Windows
still builds. When the looks are good and the whole run is green (publishing doesn't check `gates` and
`linux_check` again), publish exactly those files, one stage after the other:

```sh
bun run release:actions:publish -- X.Y.Z --source-run-id <run> --stage android
```

Then `macos`, `linux`, `linux-arm64`, `windows-x64` and `windows-arm64`. Android goes first because it
creates the release with the tag on exactly the commit the files were built from; `macos` as the first
stage would put the tag on its own Sparkle commit. The macos stage moves main, so pull before the next
stage. Use the script, not the form on GitHub, whose defaults are a prerelease without Sparkle. Nothing
else goes onto main from the start of the held run until the last stage is done. The artifacts expire,
so don't leave a held run lying. The phone's update that ends a normal run is skipped too; send it with
the OTA-only release. A `--build-only` run can never be published.

While one platform is still missing (15.1.0: Windows followed hours after the others):

- **The download page has to work.** Right after the first stage, open all eight links of
  `https://ghostex.dev/download/<platform>` (`windows-x64`, `windows-arm64`, `macos-arm64`,
  `linux-appimage-x64`, `linux-appimage-arm64`, `linux-deb-x64`, `linux-rpm-x64`, `linux-tar-x64`)
  and follow each to its file. A missing file falls back to `LAST_COMPLETE_VERSION` in
  `src/routes/download/$platform.tsx` of `maddada/maddada-com`; raise it once a release is complete.
- **Linux isn't offered the version yet,** because it asks `releases/latest`, which is marked only once
  every desktop platform is out. macOS and Windows are, as soon as their own stage is through. If a
  platform is given up for this version, mark it by hand with
  `gh release edit vX.Y.Z --repo maddada/Ghostex --latest`, but never without Windows x64: Linux reads
  the version from `releases.win-x64-stable.json`. Don't add that file by hand: Windows reads it too.
  Mark it by hand as well when `release-amend-existing.yml` added the last missing platform: only the
  publish stages set the mark.
- **The README's Android link needs the APK on the Latest release.** The mark doesn't wait for Android,
  so if the desktop is complete first, that link is dead until the Android stage is through.
- **Look at the mark once after the second stage:** `gh api repos/maddada/Ghostex/releases/latest --jq .tag_name`
  must still name the previous version.
- **The publish command stops at the second stage** when `build/release-gpui/source-run-<run>/release-plan.json`
  is still there from the first. Delete that one file before each stage. A `--dry-run` of every stage
  before the first real one finds such things.

The tag is created at the dispatched commit, which is HEAD at dispatch and not
necessarily the prepare commit (v10.9.0 is at 9f8d3bb6e, two commits after
`chore: prepare 10.9.0`).

### 5. Watch

A full run takes about 50 minutes (10.9.1: dispatched 15:21, Linux live 15:46,
Android 15:57, macOS and Windows about 16:10). Watch without flooding the
context:

```bash
bun run release:watch -- --run <run-id> --exit-on-change --interval 120   # run in the background; re-launch after each exit
```

Job shape worth knowing while watching (since 2026-10-07, first shipped with
the release after 10.14.0; watch that one closely):

- Each Windows architecture is two jobs. `windows_<arch> / native runtime (<arch>)`
  compiles gxserver, ghostex, wmx and the prompt editor (~12 min) and uploads
  them as `release-windows-native-runtime-<arch>`; `windows_<arch> / build`
  compiles the desktop app at the same time, then waits for that artifact
  ("Await the native runtime binaries of this run"), downloads it and packages.
  If the runtime job fails, the build job fails at that wait with the artifact
  list; read the runtime job's log, not the build job's.
- macOS compiles gxserver before it waits for the Linux runtime artifacts, so
  "Await the runtime artifacts of this run" now comes after
  "Cargo build gxserver" and is usually short.
- Since 2026-10-19 (first shipped with the release after 10.27.0; watch that
  one closely): macOS "Cargo build gxserver" uses the pinned Rust, so
  "Stage macOS runtime" should be about 5-8 minutes shorter (no second gxserver compile), and
  "Cargo build ghostex-gpui" builds only the two shipped binaries. Each Windows
  job restores the pinned Zig from the Actions cache ("Restore the pinned Zig
  toolchain"; the first run after a change to `prepare-zig.ps1` misses and
  downloads it) and skips the VS Code source clone in its compile step. With
  signing off or with Certum, the build job runs the single "Stage and package
  the installer and update packages" step and every SignPath step is skipped;
  Certum adds "Install SimplySign Desktop" and "Log in to SimplySign" right
  before it and "Log out of SimplySign" at the end. In a healthy run the login
  log says `Submitted the SimplySign login (attempt 1)` then
  `SimplySign mounted CN=Open Source Developer Mohamad Yahia Youssef ...`
  within seconds, and the package step ends with
  `Checked 9 Windows files: every one is Valid, signed by E81BEDC9... and timestamped`.
  **If "Log in to SimplySign" fails mid-release**: nothing ships unsigned for
  that architecture. Read the step's `[before login]`, `[login window]` and
  `[attempt N ...]` lines (which window had the focus, what SimplySign's
  window said, whether its login window closed) and the
  `certum-diagnostics-windows-<arch>` artifact, then re-run the failed job
  once (`gh run rerun <run-id> -R maddada/Ghostex --failed`; each attempt
  uses fresh codes) or recover with `--reuse-from-run` as in step 6. If it
  fails the same way again, don't turn signing off: report the step and its
  error to the user (an invalid-code or blocked-account message from
  SimplySign needs the user and a new activation QR; `docs/code-signing.md`,
  "If the SimplySign login fails during a release"). A
  `--reuse-from-run` of a run with a different signing mode rebuilds both
  Windows platforms, because the signing mode is part of their fingerprint.
- Each Windows build job also reuses the libghostty-vt terminal library
  between releases ("Restore the libghostty-vt build output" before the
  compile, "Save the libghostty-vt build output" right after it on a miss; the
  job summary says hit or miss). The key is the Ghostty gitlink,
  `apps/desktop/build.rs`, `prepare-zig.ps1` and the runner image, so the
  first release after any of those changes, or after a runner image update,
  builds it with Zig again (about 7 minutes on ARM64, 2-4 on x64). The compile
  log says `libghostty-vt cache hit` or `cache miss`. A build that fails with
  "holds libghostty-vt for key …" or "refusing a partial libghostty-vt cache"
  means the restored folder does not match its key. Nothing stale ships, but
  every redispatch restores the same entry, so ask the user before deleting it
  (`gh cache delete <key> -R maddada/Ghostex`, key from the restore step's log),
  then redispatch; the next run builds and stores it fresh.
- Each macOS run keeps a private symbol map, the Actions artifact
  `ghostex-symbols-X.Y.Z-macos-arm64-<build id>` (90 days, never on the
  release). The build id is the one a crash report prints. It holds
  `ghostex-gpui.map` (ld64's link map: every function's address, the C
  libraries' included) and a README on reading a frame against it:
  `gh run download <run> -R maddada/Ghostex -n ghostex-symbols-…`. "Keep the
  symbol map of this build" only warns when no map matches the shipped binary;
  then nothing is uploaded, and the release goes on.
- `cargo --timings` reports: `cargo-timings-macos-arm64`,
  `cargo-timings-windows-<arch>` (desktop crate) and
  `cargo-timings-windows-<arch>-runtime` (gxserver, wmx, prompt editor). Open
  `cargo-timing.html` to see which units fill a slow compile.
- macOS retries two Apple network flakes on its own: codesign's "The timestamp
  service is not available" (3 attempts) and a stapler NSURLErrorDomain or
  "The network connection was lost" error (classified retry, 3 attempts). Any
  other codesign or stapler failure still fails the job at once.

Exit codes: `0` finished, `1` a job failed, `2` `--max-minutes` elapsed, `3` `gh` failed five polls in a row. With
`--exit-on-change`, a stdout line `run <id> completed:` means the run is over,
while any other exit `0` means only that a job changed state.

### 6. When a job fails

1. Read only the failed job's log: `gh run view <run-id> --repo maddada/Ghostex --json jobs`
   for the job id, then `gh api repos/maddada/Ghostex/actions/jobs/<job-id>/logs > job.log`.
2. Classify it: `bun run release:classify -- job.log` prints `TRANSIENT` (exit
   0, a network/runner hiccup), `FATAL` (exit 1, compiler, signature, integrity
   or test failure) or `CANCELLED` (exit 2, check whether a sibling failed first).
3. **Transient, or fatal and fixed on `main`** while the tag does not exist yet,
   or the tag exists from a partial staged publish: redispatch the same version
   reusing everything that already built:
   `bun run release:actions -- X.Y.Z --reuse-from-run <failed-run-id>` (add
   `--skip-*` flags to limit the scope to the failed platforms). Its stages
   amend the live release.
   A Windows platform is reused or rebuilt as a whole: reuse only ever reads
   the `windows_<arch> / build` job's provenance, so a failed
   `native runtime (<arch>)` job means its `build` job failed too and both
   rerun on the redispatch. Re-running only the failed `build` job in the same
   run also works when its runtime job succeeded: the runtime artifact stays
   on the run (unverified: no Windows job has been re-run this way yet).
4. **`gates` failed only** (typecheck/test): fix it, push, and redispatch with
   `--reuse-from-run`. Builds are reused, and only the publish stages waited on gates.
5. **Every product built but publishing failed**: re-run the publish only,
   from the recorded plan: `bun run release:actions:publish -- X.Y.Z --source-run-id <run-id> [--stage macos|android|linux|linux-arm64|windows-x64|windows-arm64]`.
6. **A platform failed and the release is already public** (another stage
   created the tag): rebuild **that platform from the release's own sources**.
   Don't ask; this is the user's standing choice. Builds always come from
   current `main`, so main's tree is set to the release's sources for one dispatch:
   1. Fix the failure on `main` first (normal commit, pushed), so the fix is
      known to work.
   2. Make a commit whose tree is the tag's tree plus only that fix. With a
      clean tree (step 2; this rewrites every tracked file, so never run it over
      someone's uncommitted work):
      ```bash
      git restore --source=vX.Y.Z --staged --worktree -- .   # also removes files added after the tag
      git cherry-pick --no-commit <fix-sha>                  # resolve by hand if it conflicts
      git diff --cached --stat vX.Y.Z                         # only the fix's files may differ
      git commit -m "chore(release): restore the X.Y.Z sources on main for the <Platform> rebuild"
      git push origin main
      ```
      Submodule pointers (`apps/mobile/app`, `.dependencies/*`) go back with the
      tree, as they did in 10.9.0.
   3. Dispatch only the failed platform, reusing everything else from the
      failed run. The 10.9.0 Windows scope (run 36885477559) was
      `bun run release:actions -- X.Y.Z --skip-macos --skip-sparkle --skip-linux --skip-android --reuse-from-run <failed-run-id>`.
      Swap the `--skip-*` flags for the platform you need. A macOS rebuild keeps
      Sparkle on, since its appcast entry was never written (unverified: no
      macOS rebuild has been done this way).
   4. Wait until that run's `prepare` job has **succeeded**, then
      `git revert --no-edit HEAD` (the restore commit) and push. That gives
      `Revert "chore(release): restore ..."`. Reverting before `prepare` passed
      killed the first 10.9.0 attempt (run 36884637494). Nobody may push in that window.
   5. Watch the rebuild to the end, then check the release's assets (step 8).

   **When a desktop platform failed, the phone update waits too**: `publish_ota`
   runs only when every desktop stage of its run succeeded and Android was
   built in that run. If the release has a new phone runtime, add
   `--force android` instead of `--skip-android` to the rebuild. It rebuilds
   the same app and then publishes the update. Without it nothing is served
   on the new runtimes, and `release:ota` refuses them until the next full
   release (14.1.0's Linux rebuild).

   **Adding Linux ARM64 to a release that is already public** (10.27.0 was the
   first) follows the same restore, dispatch and revert steps, with the Linux
   ARM64 commit(s) as the fix and this scope:
   `bun run release:actions -- X.Y.Z --only-linux-arm64 --skip-gxserver-linux-arm64 --reuse-from-run <release-run-id>`.
   Skipping the runtime is deliberate: the packages then embed the release's live
   `gxserver-linux-arm64.tar.gz` (the job checks it against GitHub's digest and
   the release provenance) instead of rebuilding it, because the live macOS app
   sealed those bytes. Wait for `gxserver-linux-arm64.tar.gz` to be live on the
   release before dispatching. The `linux-arm64` stage amends the release and
   adds the ARM64 group to the Linux line of the download block.

   Earlier releases sometimes shipped the next patch instead (10.9.0 macOS →
   10.9.1). Do that only if the restore-and-rebuild fails twice, and say so in
   the report. The same-version amend workflow (`release-amend-existing.yml`)
   builds current `main` under the old version number; don't use it.
7. Never move or delete a public tag, and never re-run a whole release for a
   version that is already live.

### 7. Publish side effects (automatic; check they happened)

- **Sparkle (macOS auto-update)**: the macOS stage commits `appcast.xml` as
  `chore: release X.Y.Z` to `main`. Run `git pull --ff-only` afterwards.
- **Windows auto-update**: Velopack `releases.win-*-stable.json`, `RELEASES-*`
  and `*.nupkg` assets on the GitHub release (`windows-update-feed.mjs`).
- **Android**: `ghostex-android.apk` on the GitHub release, built from the
  `apps/mobile/app` submodule at the dispatched commit.
- **Phone runtimes**: when the release ships a new iPhone or Android runtime
  (`ota-runtime-version.js`, below), replace the row in the table at the
  top of `ai/phone-apps.md`. Every phone change is checked against that table
  before it lands.
- **Google Play: only when the Android native side changed** (user decision
  2026-12-17: "we shouldn't release all apk versions to play store, only when
  we have a change on the native side that needs new release on play store
  (since we do RN"). Play users get JavaScript changes over the air like every
  other phone (since 2026-12-25, `tooling/release-mobile/ota-server/README.md`,
  "The Google Play app"), so a new Play build is needed only when the Android runtime
  changed. The Play build is a separate workflow, "Release mobile Android to
  Google Play" (`release-mobile-android-play.yml`), which builds
  `ghostex-android-play.aab` without the self-updater. After every stable
  release, compare the release's Play runtime
  (`GHOSTEX_ANDROID_SELF_UPDATE=0 node apps/mobile/app/scripts/ota-runtime-version.js android`
  in the released checkout; without the variable it prints the direct
  download's, which is always different) with `playRuntime` in
  `tooling/release-mobile/play-store/production.json`, the last build on
  Play's production track:
  - **Same runtime**: skip Play and say so in the report in one line ("Play:
    no native change, stays on X.Y.Z").
  - **Different runtime**: upload to production without asking:
    `gh workflow run release-mobile-android-play.yml --ref vX.Y.Z -f version=X.Y.Z -f track=production -f release_status=completed`,
    watch the run (its log ends "Committed: X.Y.Z is on the production track"),
    then commit the `production.json` its last step prints (also in the run's
    summary). Until that is on main, Google Play phones get no updates. It has no
    `liveVersion` yet: add it with the version once
    `curl -s 'https://play.google.com/store/apps/details?id=io.ghostex&hl=en' | grep -oE '\[\[\["[0-9.]+"\]\]'`
    prints it. Play phones offer a newer app only for `liveVersion`. Google then
    reviews it (Play Console > Publishing overview shows "Changes in review";
    managed publishing is off, so it goes live by itself once approved).
  Never send a stable release to the `internal` track only: until 17 Dec 2026
  every upload went there, so Play users stayed on 11.8.0 for weeks. Skip
  Play while `gh secret list` shows no `GOOGLE_PLAY_SERVICE_ACCOUNT_JSON`.
- **Homebrew**: the official cask is updated by Homebrew's autobump bot, which
  opens the `ghostex X.Y.Z` PR on Homebrew/homebrew-cask (e.g. #291473 for 10.9.1)
  within about half an hour of the release; our workflow no longer opens one (user
  decision 2026-10-04; its token had no write access to the fork and every run since
  10.0.1 failed with HTTP 404). There is no Homebrew job and no Homebrew token
  any more, and the personal `maddada/homebrew-tap` is not touched (its Ghostex
  cask is deprecated; user decision 2026-10-16). Check the official cask with
  `gh pr list --repo Homebrew/homebrew-cask --search ghostex --state all --limit 3`.
  If no PR appears within a few hours, open it ourselves: `HOMEBREW_GITHUB_API_TOKEN=... node tooling/release-gpui/publish-homebrew-cask.mjs --version X.Y.Z --publish --official`
  (`tooling/release-gpui/homebrew-cask-setup.md`).
- **AUR (`ghostex-bin`)**: automatic (user decision Q2160, 10 Nov 2026). The
  Linux x64 stage's publish job pushes the package as a co-maintainer a minute
  or two after it uploads the Linux assets (stable releases only, and only
  when no newer release is out). It never fails or holds the release: the
  AUR steps continue on error and stop after 5 minutes. Don't push the AUR by
  hand during a release. After the release, check it:
  - `curl -s "https://aur.archlinux.org/rpc/v5/info?arg[]=ghostex-bin" | jq -r '.results[0].Version'`
    should print `X.Y.Z-1`;
  - the Linux stage run's summary says "AUR ghostex-bin: Pushed ghostex-bin
    X.Y.Z to the AUR." (or "already at X.Y.Z" when Alp, the package's creator
    and other maintainer, pushed it first; that is fine).
  If the summary says "was NOT updated" (with a warning annotation "AUR
  ghostex-bin not updated"), report it in one line and read the reason:
  - "The AUR refused the ... push" (permission denied, not allowed to push):
    the key is not on an AUR account that co-maintains `ghostex-bin` (no
    secret, a replaced key, or co-maintainer access removed). Tell the user;
    don't retry, and don't create accounts or keys. The fix is the one-time
    setup in `tooling/packaging/aur/ghostex-bin/README.md`.
  - A timeout or "Could not clone" (the AUR down or slow): tell the user in
    one line and leave it. Don't re-run the publish job for it (that re-runs
    the whole Linux publish); the next release pushes its version, and Alp may
    push this one meanwhile. The private key lives only in the repository
    secret, so there is no local key to push with by hand.
  - "AUR_SSH_PRIVATE_KEY is not configured" in the gate step: the secret was
    never added or was removed; tell the user.
- **WinGet (`maddada.Ghostex`)**: automatic, and not ours. A community bot
  (SpecterShell/Dumplings, PR author `spectopo`) opens the
  `New version: maddada.Ghostex version X.Y.Z` PR on microsoft/winget-pkgs
  within about half an hour of the release, and Microsoft merges it a few hours
  later (11.13.0: PR #485720, opened 08:12 UTC, merged 11:00 UTC). After the
  release, check it:
  `gh pr list --repo microsoft/winget-pkgs --search "maddada.Ghostex in:title" --state all --limit 3`,
  and read the PR's `maddada.Ghostex.installer.yaml`: the `arm64` entry must
  point at `ghostex-X.Y.Z-windows-arm64.exe`. Until the bot's script is fixed
  (its arm64 block matched `x64`; found 2026-11-21, 11.13.0's fix is
  winget-pkgs PR #485950), it points at the x64 installer: say so in the report.
  If no PR appears within a few hours, open it ourselves from Windows (or
  anywhere with `wingetcreate`) with a GitHub token that has `public_repo`:
  `wingetcreate update maddada.Ghostex --version X.Y.Z --urls "https://github.com/maddada/Ghostex/releases/download/vX.Y.Z/ghostex-X.Y.Z-windows-x64.exe|x64" "https://github.com/maddada/Ghostex/releases/download/vX.Y.Z/ghostex-X.Y.Z-windows-arm64.exe|arm64" --release-notes-url https://github.com/maddada/Ghostex/releases/tag/vX.Y.Z --submit --token <token>`.
  Never run that while the bot's PR is open: winget-pkgs closes duplicates.
  A CI job could run the same command (or the `vedantmgoyal9/winget-releaser`
  action, which needs a fork of winget-pkgs on the token's account and a
  classic token with `public_repo`), but with the bot already submitting every
  release it would race it and open duplicates, so we keep the check and the
  manual fallback instead.
- **SmartScreen reputation (not automatic; once a week at most, for the newest
  live release, not every release)**: user, 2026-11-29: "Maybe lets not spam
  them every release do once a week instead". So skip it in a release's own
  steps when the last submission was under a week ago, and submit the newest
  live release's installers once a week has passed. The Windows installers are signed (Certum OV, issued 2026-11-09), but
  a certificate this new has no SmartScreen reputation yet, so a browser
  download says "Windows protected your PC" until enough people run it. Submit
  both installers, `ghostex-X.Y.Z-windows-x64.exe` and
  `ghostex-X.Y.Z-windows-arm64.exe`, to Microsoft's file submission portal,
  https://www.microsoft.com/en-us/wdsi/filesubmission, signed in with the
  user's Microsoft account, as a **Software developer**, product **Microsoft
  Defender SmartScreen**, saying the file is a clean, signed installer of our
  own app (publisher "Open Source Developer Mohamad Yahia Youssef") wrongly
  warned about. This needs the user's sign-in in a browser: a coordinator hands
  it to the user's Grok Bot, it is not a CI step. Put the submission IDs the
  portal returns in the report. The release notes, README and Help already tell
  people to use the PowerShell install (no SmartScreen prompt) or click More
  info, then Run anyway.
- **Component tags** (code-server, CEF) go to the components repo with
  `GHOSTEX_COMPONENTS_GITHUB_TOKEN`. They are automatic.
- **Signed agent skills (not automatic; every release, once the release is live)**:
  installed apps update Ghostex's bundled skills only from a list Ghostex signed
  (`server/src/agent_skills_remote.rs`, #495 follow-up). Once the release is live, sign
  the skills at the release tag:
  `gh workflow run publish-agent-skills.yml --repo maddada/Ghostex --ref vX.Y.Z`,
  then watch it (`gh run list --repo maddada/Ghostex --workflow publish-agent-skills.yml --limit 1`).
  It replaces `ghostex-skills.json` on the `agent-skills` release. Check the list names the
  tag's commit:
  `gh release download agent-skills --repo maddada/Ghostex -p ghostex-skills.json -O - | jq -r .statement | sed -n 2p`
  must equal `git rev-list -n 1 vX.Y.Z`. **11.1.1 is the first release that needs it**: until
  it runs once, no install picks up a skill update, so don't report 11.1.1 done before it
  has. If it fails, read its log; a missing or wrong `GHOSTEX_COMPONENT_SIGNING_KEY` secret
  stops it before anything is uploaded.

### 8. Verify

```bash
gh release view vX.Y.Z --repo maddada/Ghostex --json isDraft,isPrerelease,assets --jq '.isDraft,.isPrerelease,(.assets[].name)'
```

Expect about 29 assets: `ghostex-X.Y.Z-arm64.dmg`, `ghostex_X.Y.Z_amd64.deb`,
`ghostex-X.Y.Z-1.x86_64.rpm`, `ghostex-X.Y.Z-linux-x64.tar.zst`,
`ghostex_X.Y.Z_arm64.deb`, `ghostex-X.Y.Z-1.aarch64.rpm`,
`ghostex-X.Y.Z-linux-arm64.tar.zst`, `ghostex-X.Y.Z-linux-{x64,arm64}.AppImage` with its `.AppImage.zsync`,
`ghostex-X.Y.Z-windows-{x64,arm64}.exe`, the Velopack
files, `ghostex-android.apk`, `gxserver-linux-{x64,arm64}.tar.gz`,
`gxserver-wsl-windows-{x64,arm64}.zip` and `release-provenance-X.Y.Z.json`.

The body must start with the download block, and every customer asset
(DMG, both Windows installers, the x64 and ARM64 deb, rpm,
tarball and AppImage, APK) must be linked there; `release:verify` checks both. Checksums, Velopack files,
gxserver runtimes, the AppImage `.zsync` files (read by AppImage managers for updates) and provenance stay as unlisted assets.

From Windows (the normal case), skip the macOS-only DMG and Homebrew checks.
Also skip the repo check, because `main` has moved past the tag by now:
`bun run release:verify -- X.Y.Z --run-id <run-id> --skip-dmg --skip-brew --skip-repo`.
It prints a PASS/FAIL table covering provenance, Sparkle and Android. Pull
`main` first: `changelog-section` reads the local `CHANGELOG.md`. On Windows
`live-appcast` is a WARN, not a FAIL, because xmllint is missing there (the
appcast fields are still checked; only well-formedness is not). A
`provenance` or `planned-products-live` FAIL naming products whose assets
are live means their records are missing from `release-provenance-X.Y.Z.json`;
report it, since the next release's planner cannot reuse those products.
Optional, on a Mac after `brew update`, the full check with no skip flags:
`bun run release:verify -- X.Y.Z --run-id <run-id>`.

**Windows signatures (every release since 11.3.0).** For each architecture,
download `ghostex-X.Y.Z-windows-<arch>.exe` and
`Ghostex-X.Y.Z-win-<arch>-stable-full.nupkg` from the release, unzip
`lib/app/Ghostex.exe` and `lib/app/resources/native/gxserver.exe` from the
package, and verify those three files: on Windows `signtool verify /pa /v <file>`
must end with `Successfully verified`, name `Open Source Developer Mohamad Yahia Youssef`
(SHA1 hash `E81BEDC91DEA38C8BB2DA3651E161ADA280B6734`) under `Certum Trusted Network CA`,
and say `The signature is timestamped`; on a Mac use `osslsigncode verify`
as in `docs/code-signing.md` ("After a release: check the signatures"), which
must print `Serial : 0436C352E3CB5E9769206A31B40CE463`,
`Timestamp Server Signature verification: ok` and `Succeeded`. Put the
result for both architectures in the report. An unsigned or invalid file is a
release defect: report it at once.

### 8a. Website docs

Merge the draft pull requests in `maddada/maddada-com` whose feature is in this
release, deploy with `vp run deploy` in that repository, and check that each
page loads at `https://ghostex.dev/docs/<section>/<page>`.

### 8b. The small Mac installer, when it is wanted

A second, smaller Mac download made from the release that is already out. It is no part of the release: a failure
here changes nothing that is published, and the release is done without it. Start it only when the whole release run
has finished. The steps (build and check, test, publish, `release:verify`) are in `ai/mac-installer.md`, "For each
release". Never publish one that wasn't tested.

### 9. Announce in Discord #announcements

**The release is not done until it is announced.** Once it is live (step 8
passed), post it in the Ghostex Discord #announcements channel:
https://discord.com/channels/1503822256953102336/1510637303964635137 (guild
1503822256953102336, channel 1510637303964635137). Releases 11.14.0 through
12.1.1 went out without a post (2026-11-25), so never skip this step.

- **Post:** a short first line (`**Ghostex X.Y.Z is out**`), then the 5 to 10
  biggest highlights from the CHANGELOG section as short bullets in plain
  words, then the release link
  (`https://github.com/maddada/Ghostex/releases/tag/vX.Y.Z`). Discord markdown,
  under 2000 characters, no screenshots unless asked. When a patch replaced
  the release (11.8.0 then 11.8.1), say which version to get and link it.
- **Words:** friendly; no em dashes; no internal project names and no
  security-report wording. Thank outside contributors in one line if it fits.
- **How:** through the Composio Discord connector, as 11.5.0 to 11.13.0 were
  (11.5.0 used a temporary webhook named "Ghostex", deleted after posting).
  Put the message id in the report.
- **If you can't post it** (no connector, no permission, a thread told to
  post nothing outside): the release still isn't done. The report (step 10)
  lists it under **❓ Needs you** with the channel link and the exact post
  text in a ``` block, ready to paste.
- **OTA-only release:** when it changes something people see on their phone,
  announce it the same way (first line `**Ghostex phone update**`, the
  changes as bullets, no release link since there is none). A fix nobody
  notices needs no post.

Save the text you posted (or drafted) in the release's work folder, so the
next release can match its tone.

### 10. Report to the user

First tell the coordinator's work items once the release is live:
`ghostex coordinator item delivered release vX.Y.Z` and, since a full release
also publishes the phone update, `ghostex coordinator item delivered ota vX.Y.Z`
(add `--coordinator <ref>` from a thread). Each lists the items that waited
on it; check each one's commit is in the tag (`git merge-base --is-ancestor
<sha> vX.Y.Z`, or the phone commit the tag records) and finish it with
`item done`.

- the version, the run URL, the release URL, and the wall time;
- each platform: live, reused or failed, plus what you did about each failure;
- the release-point sha, the Sparkle appcast commit, and the Homebrew PR (number and state);
- the "Publish agent skills" run (URL and result) and the commit its signed list names;
- anything left for them: a missing Homebrew PR, or a platform whose
  rebuild failed twice;
- the other computers (step 2): which were checked clean, whose work was
  pushed for this release, and any that was offline and released without
  ("M7-DESKTOP not checked: offline, last seen Nov 14 05:07");
- a reminder that `main` received the bot's `chore: release X.Y.Z` commit, so
  every machine should pull.
- the Discord post (step 9): its message id, or, if it isn't posted, a
  **❓ Needs you** item with the channel link and the exact post text in a
  ``` block. Don't call the release done without one of the two.

## Don'ts

- Don't dispatch for real before the smoke test (step 3a) has no Stop; warnings alone don't hold it.
- Don't build, sign or notarize locally, and don't install into `/Applications`.
- Don't cut a full release only to ship phone JavaScript; use `bun run release:ota`.
- Don't hand-edit `appcast.xml` or the casks.
- Don't make the tree clean by stashing, cleaning, resetting or ignoring
  other people's work: commit and push it (step 2). Only `*.orig`/`*.rej`
  patch leftovers inside `.dependencies/` get deleted.
- Don't report a release as done before its Discord #announcements post is
  out, or handed to the user under Needs you with its text (step 9).
- Don't push to `main` during the first minutes of a run, before `prepare` passes.
