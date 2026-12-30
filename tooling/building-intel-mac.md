# Building Ghostex for Intel Macs

The default macOS app is arm64. Intel (`x86_64`) is an explicit build. Set `GHOSTEX_MACOS_ARCH=x86_64`. Leaving the variable unset keeps the existing arm64 path.

This note records what an Intel build needs. It does not change the arm64 release workflow, artifact names, signing, notarization, or update feed.

## Machine

- macOS 15 or newer. The app and its helpers use `MACOSX_DEPLOYMENT_TARGET=15.0`.
- Xcode with the Metal toolchain. The Intel build recorded here used Xcode 26.6.
- A native Intel Mac, or an Apple Silicon Mac with Rosetta 2. On Apple Silicon, run the packaging command under `arch -x86_64` so native libraries such as libvpx configure for `x86_64` rather than `arm64`.
- Zig 0.17.1 for the target architecture. GhosttyKit is built as a universal xcframework.
- Rust 1.101.0 with the `x86_64-apple-darwin` target.
- Node and Bun at the versions pinned by the checkout. The bundled Node runtime is selected for `x86_64` and downloaded as the darwin x64 build. VS Code (`code-server`) is not supported on Intel Macs yet, so the Intel workflow skips checking it out and the Code view reports that it is not supported yet.
- `nasm`, `ninja`, `cmake`, and static `x264` and `opus` built for macOS 15. Homebrew bottles on a newer macOS can be built for that newer macOS, and the screen helper refuses libraries whose minimum OS is above 15.0.

## Architecture switch

`GHOSTEX_MACOS_ARCH` accepts `arm64` or `x86_64`. The desktop scripts already understand `x86_64`:

- gxserver, zmx, and the other Rust helpers build for `x86_64-apple-darwin`.
- CEF is staged from the `x86_64` distribution.
- GhostexEditor is built with `GHOSTEX_EDITOR_ARCH=x86_64`.
- The packaged app, `gxserver`, and `zmx` are checked with `lipo`.

First-use recipes call Intel macOS `darwin-x64`. The runtime packager maps `GHOSTEX_MACOS_ARCH=x86_64` to that name. arm64 stays `darwin-arm64`.

## Command

From the repository root, after the submodules and JavaScript dependencies are installed:

```bash
export GHOSTEX_MACOS_ARCH=x86_64
export MACOSX_DEPLOYMENT_TARGET=15.0
cargo xtask start --build-only --optimized --verbose
```

On Apple Silicon, run that command under Rosetta:

```bash
arch -x86_64 /bin/bash -lc 'cargo xtask start --build-only --optimized --verbose'
```

The staged app is `apps/desktop/build/macos.noindex/Ghostex.app`.

GhosttyKit, if it is not already present:

```bash
cd .dependencies/ghostty
zig build -Demit-xcframework -Dxcframework-target=universal -Demit-macos-app=false -Doptimize=ReleaseSafe
```

Pass `-Dversion-string` when the Ghostty checkout would otherwise pick up a Ghostex tag that is not a Ghostty `vX.Y.Z` tag.

## Static libraries and cross builds

The screen helper links static x264 and Opus from pkg-config. Point `PKG_CONFIG_LIBDIR` at those libraries when they are not the Homebrew copies.

`tooling/build-screen-helper.sh` passes `--target x86_64-apple-darwin`. Cargo's pkg-config crate treats any `--target` as a cross build, so the script sets `PKG_CONFIG_ALLOW_CROSS=1` when a target triple is set. A native arm64 build still selects the arm64 libraries because the host and the target match.

The video converter builds libvpx and libopus from source. Build it on an x86_64 process. An arm64 configure step produces arm64 objects that will not link into the Intel converter.

## Microphone driver test

`apps/desktop/native/macos/ghostex-microphone/build.sh` runs a dlopen test when the requested architecture matches `uname -m`. On Apple Silicon, Apple clang still produces an arm64 test binary unless `-target` is set, and that process cannot load an x86_64 plug-in. When the physical CPU is arm64 and the requested driver architecture is x86_64, the packager passes `--no-test`. The driver is still compiled for x86_64 and checked with `lipo`. Native arm64 builds still run the test.

## Signing and packaging

Local and CI Intel builds with no Developer ID identity are ad-hoc signed:

```bash
codesign --force --sign - Ghostex.app
xattr -cr Ghostex.app
codesign --verify --deep --strict --verbose=2 Ghostex.app
```

Sign nested code before the outer app when re-signing by hand. Do not rely on `--deep` for that pass. Ad-hoc signing is not notarization. The arm64 release continues to use Developer ID signing and notarization.

Package an Intel zip separately from the arm64 release assets:

```bash
ditto -c -k --keepParent apps/desktop/build/macos.noindex/Ghostex.app Ghostex-intel.zip
shasum -a 256 Ghostex-intel.zip
```

## Opt-in CI

`.github/workflows/intel-macos.yml` runs only on `workflow_dispatch`. It builds `x86_64` on `macos-26-intel` and uploads `Ghostex-intel-macos`. It does not publish a release, and it does not run as part of the arm64 release workflow.

## What stays arm64

- Default `GHOSTEX_MACOS_ARCH` remains the physical arm64 capability.
- `.github/workflows/release-gpui-macos.yml` and the other arm64 release jobs are unchanged.
- Arm64 artifact names, Developer ID signing, notarization, and update publishing are unchanged.
