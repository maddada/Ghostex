# The small Mac installer

`apps/mac-installer` builds "Install Ghostex.app". Its disk image holds Ghostex packed far tighter than a disk image can (one xz file, `Ghostex.tar.xz`), and a double-click unpacks it into Applications and opens it. It needs no internet and leaves nothing of itself behind.

**It is not in any release.** The user's answer of 2026-12-26 was "Yes, build and test it": nothing ships it before it passed the test below on a real Mac.

Measured on the published 14.2.0 app: 99.4 MB as today's disk image, 68.2 MB packed. Unpacking took 2.4 to 3.1 s and 333 MiB of memory on a Linux cloud box, packing 3 min 18 s and 3.5 GiB.

## How it works

- Two files per release. `ghostex-<version>-arm64.dmg` stays exactly as it is: updates, Homebrew and Go back use it (user decision of 2026-10-22 in `tooling/release-gpui/macos-dmg.sh`). `ghostex-<version>-arm64-installer.dmg` is only for the website's download button.
- Ghostex goes to Applications, or to the account's own `~/Applications` when it is already there or when the account may not change Applications.
- It is unpacked beside its final place, its signature is checked, an open Ghostex is asked to close, and the old and new app change places in one step. Stopping at any point before that changes nothing.
- macOS opens Ghostex, and Ghostex starts its own server. The installer never starts either, or macOS would count them as the installer's and ask for every permission again.
- Apple approves twice: the app first (approving today's disk image approves the app inside it), then the installer's disk image, because Apple can't look into the packed file.

| Part                                                 | File                                                                    |
| ---------------------------------------------------- | ----------------------------------------------------------------------- |
| What it says                                         | `apps/mac-installer/src/messages.rs`                                    |
| Unpacking, and the packer that checks its own result | `src/payload.rs`, `src/bin/pack.rs`                                     |
| Steps, window, place, signature (macOS only)         | `src/installer.rs`, `window.rs`, `place.rs`, `signature.rs`             |
| Packing, signing, both approvals                     | `tooling/release-gpui/macos-installer.sh`                               |
| Both disk images' windows                            | `tooling/release-gpui/macos-dmg.sh`, `dmg/layout.py`                    |
| Test build and its checks                            | `.github/workflows/mac-installer-trial.yml`, `macos-installer-check.sh` |

On Linux, `cargo build` in `apps/mac-installer` builds the packer and an installer that only knows `--check <empty folder>`, which unpacks and shows no window.

## Test build

Push a branch named `mac-installer-trial/<version>`, with the newest published version so the test never puts an older Ghostex on a Mac. The repository is public, so the branch holds one commit on top of that release with only the installer's own files (no unreleased work from other branches). The workflow packs that release's own app, signs it, gets Apple's approval, installs it twice on GitHub's Mac (fresh, then over an open Ghostex) and keeps two artifacts for 14 days: the disk image, and a report with pictures. It publishes nothing.

The report has to be all PASS before a person spends time on the list below. It covers signing, both approvals, the installed files, how long it takes, and which app macOS counts the server under.

Its last lines start with "homebrew:" and are about Homebrew's file, not the installer: whether the request Homebrew sends before it uninstalls Ghostex finds and closes an open Ghostex under the name in Homebrew/homebrew-cask#314699. A FAIL there doesn't hold up the list below.

## Test on a real Mac

About 15 minutes, at a moment when no agent is busy. Steps 5 and 6 restart the computer.

1. In Safari, download the disk image artifact and open the zip. Turn Wi-Fi off.
2. Open the disk image. Its window shows one icon under "Double-click to install Ghostex". Double-click it and choose Open when macOS asks about a downloaded app.
3. With Ghostex open, it says "Ghostex is open". Choose "Close and install". Note the seconds until Ghostex is back. Expected: under 15, and no other question from macOS.
4. Turn Wi-Fi on. Your sessions are there, a message to an agent gets an answer, and a feature that uses a permission you already gave (screen capture, or a project in Documents) works without asking again. In System Settings, Privacy & Security lists no "Install Ghostex".
5. Restart the computer and open Ghostex. Again no permission question, and the sessions come back.
6. An account without administrator rights: copy the disk image to /Users/Shared and add a Standard account in System Settings, Users & Groups. Restart and log in to that account first, because two accounts can't run Ghostex at once. Open the installer: it says "Applications is locked". Choose "Install for me only". Ghostex opens with its first-run page. Log out, and delete the account if you like.
7. At the next release, let Ghostex update itself as usual. It has to come back with the new version.

Any other question from macOS, a wrong picture or a failed step: a screenshot of it is enough.

Homebrew needs no step: its file is today's disk image, which doesn't change.

## Turning it on

Only after both tests passed and the user said yes.

1. Release job: run `tooling/release-gpui/macos.sh --phase installer <version>` after `notarize`, and write to the release's output folder instead of the separate one in `phase_installer`.
2. Name the file where a release's files are listed: `product-inputs.mjs` (macos-arm64 artifacts and paths; take `apps/mac-installer` out of `IGNORED_FOR_RELEASE`), `assemble.mjs`, `customer-downloads.mjs`, `release-final-verify.mjs`. `appcast-advance.mjs` and `publish-homebrew-cask.mjs` keep today's file.
3. Lower its ceiling in `size-budgets.json` (75 MB now) to just above the first real size.
4. Website (`maddada-com`): `src/routes/download/$platform.tsx` and the docs page `ghostex-docs/docs/install.mdx`, only once a release with the file is out.
