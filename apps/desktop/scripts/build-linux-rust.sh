#!/usr/bin/env bash
set -euo pipefail

# Builds the two Rust binaries the Linux package ships: the app and its CEF
# helper. `cargo xtask start` runs this with GHOSTEX_LOCAL_START=1 in the
# background while server/package-remote-linux.mjs builds gxserver, then hands
# the result to build-linux-app.sh through GHOSTEX_GPUI_USE_PREBUILT_RUST=1.
# Release packaging (`linux-stage.sh --phase build-desktop`, `build-linux-app.sh`,
# and `warm-rust-build-cache.yml`) runs this without GHOSTEX_LOCAL_START, with
# release-size.toml and the exact same two binaries (skipping the eight demo,
# smoke and Windows binaries that `--bins` used to compile).
#
# CDXC:Build 2026-11-14 WHY: Linux local starts compiled the desktop crate as a
# full opt-level 3 release with every demo binary (about 185 s for a one-line
# edit on a Ryzen 9 5900XT). macOS local starts already built only the shipped
# binaries at opt-level 0 with incremental codegen (build-macos-rust.sh,
# CDXC:Build 2026-09-23); the same flags take that edit to about 20 s here.
# CDXC:Release 2026-12-27 WHY: owning the release cargo invocation here (mirroring
# build-macos-rust.sh) lets linux-stage.sh --phase build-desktop compile the
# desktop crate in parallel with gxserver (eliminating 15-17 minutes of idle
# wait in release-gpui-linux.yml), keeps build-linux-app.sh and warm-rust-build-cache
# on one identical command, and drops the eight unshipped binaries from Linux releases.
# SEE-ALSO: build-macos-rust.sh, server/package-remote-linux.mjs
# (--local-start), tooling/xtask/src/start/mod.rs (KACHE_INCREMENTAL_CRATES,
# without which kache strips the incremental flag).

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GPUI_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

# Must match build-linux-app.sh: cef-dll-sys reruns its build script (and
# downloads CEF into OUT_DIR) whenever CEF_PATH differs between builds.
export CEF_PATH="${CEF_PATH:-$GPUI_DIR/build/cef-cache}"
# shellcheck source=cef-distribution.sh
source "$SCRIPT_DIR/cef-distribution.sh"
ghostex_prepare_versioned_cef_path "$CEF_PATH" >/dev/null

cargo_args=(build --release --bin ghostex-gpui --bin ghostex-gpui-cef-helper)
if [[ "${GHOSTEX_LOCAL_START:-0}" == "1" ]]; then
	cargo_args+=(--config "$GPUI_DIR/local-start/incremental.toml")
	# CDXC:Diagnostics 2026-11-19 SEE-ALSO: the dev-build freeze detector (src/freeze_detector/heartbeat.rs); only local starts turn the feature on, never `cargo xtask build` or a release.
	cargo_args+=(--features freeze-detector)
	# CDXC:Release 2026-11-19 WHY: this build installs into /opt/ghostex like a package, and every rebuild ends the running app without a clean quit, so the go-back check (src/go_back/mod.rs, release_install) counted each rebuild as a crash of the new version and showed "isn't working on this computer" at launch. The feature tells it this is not a release.
	cargo_args+=(--features local-start)
	if [[ "${GHOSTEX_START_OPTIMIZED:-0}" != "1" ]]; then
		cargo_args+=(--config "$GPUI_DIR/local-start/opt0.toml")
	fi
else
	cargo_args+=(--config "$GPUI_DIR/release-size.toml")
fi
case "$(printf '%s' "${GHOSTEX_CARGO_TIMINGS:-0}" | tr '[:upper:]' '[:lower:]')" in
1 | true | yes | on)
	cargo_args+=(--timings)
	;;
esac

cd "$GPUI_DIR"
# The component signing key never reaches cargo, build scripts or the compiler wrapper.
unset GHOSTEX_COMPONENT_SIGNING_KEY
exec cargo "${cargo_args[@]}"
