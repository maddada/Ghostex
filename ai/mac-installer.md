# The small Mac installer

`apps/mac-installer` builds "Install Ghostex.app". Its disk image holds Ghostex packed far tighter than a disk image can (one xz file, `Ghostex.tar.xz`), and a double-click unpacks it into Applications and opens it. It needs no internet and leaves nothing of itself behind.

**It joins a release only after its own test.** The user said "Yes, build and test it" (2026-12-26), and on 2026-12-27 that the next release (15.0.0) may offer it once the test has passed, which agents run: "do test on mac14 please i dont want to test aything manually im tired u handle it". No release waits for it.

Measured on the published 14.2.0 app: 99.4 MB as today's disk image, 68.2 MB packed. Unpacking took 2.4 to 3.1 s and 333 MiB of memory on a Linux cloud box, packing 3 min 18 s and 3.5 GiB.

Measured on the published 14.3.0 app, on GitHub's Macs (disk image from run 52246888828, checks there and in runs 52251184681 and 52255039233, 2026-12-28): 103.8 MB as today's disk image, 72.0 MB as the installer's. Ghostex was open 10 to 22 s after the double-click, and 8 to 15 s when it replaced an open Ghostex. Packing took 7 min 18 s there, unpacking 5.3 s.

## How it works

- Two files per release. `ghostex-<version>-arm64.dmg` stays exactly as it is: updates, Homebrew and Go back use it (user decision of 2026-10-22 in `tooling/release-gpui/macos-dmg.sh`). `ghostex-<version>-arm64-installer.dmg` is a second download on the release page and, once it is there, the website's download button.
- Ghostex goes to Applications, or to the account's own `~/Applications` when it is already there or when the account may not change Applications.
- It is unpacked beside its final place, its signature is checked, an open Ghostex is asked to close, and the old and new app change places in one step. Stopping at any point before that changes nothing.
- macOS opens Ghostex, and Ghostex starts its own server. The installer never starts either, or macOS would count them as the installer's and ask for every permission again.
- Apple approves twice: the app first (approving today's disk image approves the app inside it), then the installer's disk image, because Apple can't look into the packed file.

| Part                                                 | File                                                                                                             |
| ---------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| What it says                                         | `apps/mac-installer/src/messages.rs`                                                                             |
| Unpacking, and the packer that checks its own result | `src/payload.rs`, `src/bin/pack.rs`                                                                              |
| Steps, window, place, signature (macOS only)         | `src/installer.rs`, `window.rs`, `place.rs`, `signature.rs`                                                      |
| Packing a published release, signing, both approvals | `tooling/release-gpui/macos-installer.sh`                                                                        |
| Adding the tested file to the release page           | `tooling/release-gpui/add-mac-installer.mjs`                                                                     |
| Both disk images' windows                            | `tooling/release-gpui/macos-dmg.sh`, `dmg/layout.py`                                                             |
| The workflow, and its checks on GitHub's Macs        | `.github/workflows/release-mac-installer.yml`, `macos-installer-check.sh`, `macos-installer-permission-check.sh` |

On Linux, `cargo build` in `apps/mac-installer` builds the packer and an installer that only knows `--check <empty folder>`, which unpacks and shows no window.

## For each release

Start this only when the whole release is out and its run has finished: a release that is still running stops at a file it doesn't know.

1. **Build and check.** Actions > Release Mac installer > Run workflow on `main`, with the version. It takes the published `ghostex-<version>-arm64.dmg`, checks it against the release page and its build record, packs, signs, gets Apple's approval and tries the result on macOS 15, 26 and 27. About 20 minutes. It publishes nothing. The run's summary has the run id and the file's SHA-256.
2. **Read the reports and pictures** on that run. They cover a real download (macOS's question, and Apple's servers out of reach), installing over an open Ghostex while a program runs in one of its terminals, an account that can't change Applications, a permission given to the release before it, signing, both approvals, the installed files and how long it takes.
3. **Do the update test with this file**, below.
4. **Publish, only after step 3 passed with this very file.** That is the user's one condition, and the form has a box for it: without it the run stops. `bun run release:verify -- <version>` has to pass first: a release whose Windows part still waits for a re-run is not finished. Then start the same workflow again with the version, that run's id, the SHA-256 and the box ticked. It adds the one file and its download link and proves that every other file is unchanged. It refuses when the release's Mac app was replaced after the build. Run `release:verify` once more afterwards.
5. **What the public reads.** Until the installer is on the page, the Mac download is the normal disk image (about 80 MB for 15.0.0), so no release note, post or page says 55 MB before that.
6. **Website** (`maddada-com`), once: `src/routes/download/$platform.tsx` and the docs page `ghostex-docs/docs/install.mdx`, when the first release has the file.

If a check fails, the release stays as it is, without the installer. To replace the Mac app of a release that already has the installer, delete the installer from its page first (`gh release delete-asset`), because it holds the old app; the replacement refuses to run otherwise.

## The update test

What somebody with a released Ghostex goes through, in a macOS of its own that is deleted afterwards. The workflow's checks can't show a real restart. Whether access to folders survives the update stays untested: GitHub's Macs don't guard folders, and only a person may give that access.

- **Where.** A throwaway macOS virtual machine on one of the user's Macs, while nobody works there. The coordinator or PM gives the time.
- **Never on an installed Ghostex.** A Ghostex built with `cargo xtask start` or `rebuild` has another signature. Whatever puts the released one in its place, macOS then asks for the keychain password, because Ghostex's own keys belong to the other signature (seen on macOS 15, 26 and 27), and its permissions are asked for again.
- **Limits.** [tart](https://github.com/openai/tart) unpacked in a folder of its own, not installed. The macOS image from its maker only, `ghcr.io/cirruslabs/macos-<name>-vanilla`, with its digest noted: it keeps System Integrity Protection on and signs in by itself after a restart. No Apple account in it. At least 60 GB stay free on that Mac, and enough memory. Delete the machine, the image and tart afterwards.
- **Steps.** Install the published release before this one, and start a program in a terminal. Then open the installer and choose "Close and install". Then restart the machine.
- **Passed** when, after the installer and again after the restart, Ghostex has the new version, the same sessions are listed, and macOS asks for no permission and no password that it didn't ask for before the installer. Say in the result that access to folders was not tested.
- **Nobody answers a question of macOS there.** If one comes, that is the result. The user allowed our scripts to press Allow and Open on GitHub's throwaway Macs, "Yes, on those only" (29 December 2026), so not in this machine and on no other Mac.
