#!/usr/bin/env bash
set -euo pipefail

# Builds the Mac app's crash catcher (apps/desktop/src/crash_report/catcher.rs): Sentry's native
# library with Breakpad, from the two packages in the vendored Ghostty tree. apps/desktop/build.rs
# runs this with an install prefix inside OUT_DIR and links {prefix}/lib/libsentry.a and
# {prefix}/lib/libbreakpad.a.
#
# CDXC:CrashReports 2026-12-26 WHY: these two were all the app still used of GhosttyKit, the whole
# Ghostty terminal as one library, so they are built alone, with the options Ghostty builds them with
# (its src/build/SharedDeps.zig). Zig leaves the libraries a static library links out of it, so
# Breakpad is built and linked beside Sentry.

if [[ $# -ne 2 ]]; then
	echo "usage: $(basename "$0") <install-prefix> <zig-target>" >&2
	exit 64
fi
PREFIX="$1"
TARGET="$2"

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
GHOSTTY_DIR="$ROOT_DIR/.dependencies/ghostty"
# shellcheck source=../../../tooling/zig-toolchain.sh
source "$ROOT_DIR/tooling/zig-toolchain.sh"
ZIG="$(ghostex_find_zig "$ROOT_DIR")"
# shellcheck source=macos-zig-sdk.sh
source "$ROOT_DIR/apps/desktop/scripts/macos-zig-sdk.sh"

# Downloads and compiled objects go where Ghostty's own build keeps them, not beside each package,
# where cargo would take them for changed sources.
export ZIG_LOCAL_PKG_DIR="$GHOSTTY_DIR/zig-pkg"
ZIG_BUILD_ARGS=(
	-Dtarget="$TARGET"
	-Doptimize=ReleaseSafe
	--cache-dir "$GHOSTTY_DIR/.zig-cache"
	--prefix "$PREFIX"
)
# See WRAPPER_DIR in macos-zig-sdk.sh.
if [[ -n "${WRAPPER_DIR:-}" ]]; then
	ZIG_BUILD_ARGS+=(--cache-poison=poisoned)
fi

(cd "$GHOSTTY_DIR/pkg/breakpad" && "$ZIG" build "${ZIG_BUILD_ARGS[@]}")
(cd "$GHOSTTY_DIR/pkg/sentry" && "$ZIG" build -Dbackend=breakpad "${ZIG_BUILD_ARGS[@]}")
