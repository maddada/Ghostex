#!/usr/bin/env bash
set -euo pipefail

# CDXC:Release 2026-12-27 WHY:
# build-macos-app.sh exports MACOSX_DEPLOYMENT_TARGET=15.0 before calling this
# script. Until now, tooling/release-gpui/macos.sh --phase build-desktop ran
# cargo directly without MACOSX_DEPLOYMENT_TARGET, so assemble invalidated
# cef-dll-sys, cef, apps/desktop/build.rs, ghostex-gpui-cef-helper and
# ghostex-gpui and recompiled them a second time (26m50s lost in 14.2.0 run
# 51663951225; 28m51s lost in 14.3.0 run 52082677066). Owning the deployment
# target here keeps build-desktop, assemble, warm-rust-build-cache and local
# starts on one exact environment.
export MACOSX_DEPLOYMENT_TARGET=15.0

# Builds the two Rust binaries the macOS bundle ships: the app itself and the
# CEF helper. build-macos-app.sh runs this in the foreground,
# tooling/release-gpui/macos.sh --phase build-desktop runs it before staging,
# and `cargo xtask start` runs it in the background while
# prepare-macos-runtime.sh builds gxserver, then hands the result to
# build-macos-app.sh through GHOSTEX_GPUI_USE_PREBUILT_RUST=1. Keeping the
# cargo invocation in one file means every caller compiles with identical
# flags and environment, so none invalidates another's artifacts.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GPUI_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

# cef-dll-sys resolves its CEF distribution from CEF_PATH. The bundle packager
# stages the framework from this same cache, so the two must agree (see
# cef-distribution.sh).
# shellcheck source=cef-distribution.sh
source "$SCRIPT_DIR/cef-distribution.sh"
case "${GHOSTEX_MACOS_ARCH:-$(uname -m)}" in
x86_64 | x64 | amd64) CEF_RUST_TARGET=x86_64-apple-darwin ;;
*) CEF_RUST_TARGET=aarch64-apple-darwin ;;
esac
ghostex_prepare_cef "$GPUI_DIR/build/cef-cache" "$CEF_RUST_TARGET"

# CDXC:Build 2026-09-04 WHY:
# `--bins` also compiled the three smoke/demo binaries and the Windows
# installer on every macOS start, and terminal-element-demo re-linked whenever
# terminal_element.rs changed. The macOS bundle only ships these two.
cargo_args=(build --release --bin ghostex-gpui --bin ghostex-gpui-cef-helper)

# CDXC:Build 2026-09-04 WHY:
# The desktop crate is one 170k-line leaf crate, so every local start paid a
# full non-incremental release compile of it (~27s) even for a one-line edit.
# A per-package profile override turns incremental codegen on for that crate
# only: dependencies keep their profile hash and stay served by kache, and
# release packaging (no GHOSTEX_LOCAL_START) reads release-size.toml instead.
# Do not move this into Cargo.toml or the release build inherits it.
if [[ "${GHOSTEX_LOCAL_START:-0}" == "1" ]]; then
	cargo_args+=(--config "$GPUI_DIR/local-start/incremental.toml")
	# CDXC:Diagnostics 2026-11-19 SEE-ALSO: the dev-build freeze detector (src/freeze_detector/heartbeat.rs); only local starts turn the feature on, never `cargo xtask build` or a release.
	cargo_args+=(--features freeze-detector)
	# CDXC:Build 2026-09-23 DECISION:
	# User chose opt-level 0 for the app crate on local starts, with `cargo xtask start --optimized` for performance work.
	# Measured on an M5 Pro: a one-line edit rebuilt in ~5s at opt-level 0, ~17s at 1 and ~20s at 3, and a cold compile used 71 vs 315 CPU-seconds.
	# Only this crate changes: GPUI, CEF, tree-sitter and every other dependency keep release optimization, and debug assertions and overflow checks stay off as in release.
	# SEE-ALSO: prepare-macos-runtime.sh applies the same rule to gxserver.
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
# The component signing key (release workflows set it on the steps that publish components) never
# reaches cargo, build scripts or the compiler wrapper.
unset GHOSTEX_COMPONENT_SIGNING_KEY
exec cargo "${cargo_args[@]}"
