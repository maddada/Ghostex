#!/usr/bin/env bash
set -euo pipefail

# CDXC:Terminal 2026-07-03:
# Phase 1 of the GPUI cross-platform plan renders terminals as GPUI elements
# driven by libghostty-vt, so cargo builds must produce the static archive
# from the vendored Ghostty tree instead of depending on a manually built
# artifact. apps/desktop/build.rs invokes this script with an install prefix inside
# OUT_DIR and links {prefix}/lib/libghostty-vt.a directly.
#
# The vendored Ghostty build pins a Zig series (build.zig.zon
# minimum_zig_version) while the machine default `zig` may be another version.
# tooling/zig-toolchain.sh resolves it the same way every build path does and
# fails with an install hint instead of building with a mismatched Zig.
# scripts/macos-zig-sdk.sh gives Zig a macOS SDK it can link against.

if [[ $# -ne 1 ]]; then
	echo "usage: $(basename "$0") <install-prefix>" >&2
	exit 64
fi
PREFIX="$1"

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
GHOSTTY_DIR="$ROOT_DIR/.dependencies/ghostty"
# shellcheck source=../../../tooling/zig-toolchain.sh
source "$ROOT_DIR/tooling/zig-toolchain.sh"
ZIG="$(ghostex_find_zig "$ROOT_DIR")"
echo "Zig for libghostty-vt: $ZIG ($("$ZIG" version))"
GHOSTTY_APP_VERSION="$(
	sed -n -E 's/^[[:space:]]*\.version[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' "$GHOSTTY_DIR/build.zig.zon" |
		head -n 1
)"
if [[ -z "$GHOSTTY_APP_VERSION" ]]; then
	echo "Could not resolve Ghostty app version from $GHOSTTY_DIR/build.zig.zon." >&2
	exit 1
fi

cd "$GHOSTTY_DIR"

# shellcheck source=macos-zig-sdk.sh
source "$ROOT_DIR/apps/desktop/scripts/macos-zig-sdk.sh"

# Ghostex patch (2026-07-11): cargo links only the STATIC libghostty-vt
# archive; skip the shared dylib emit. Linking a Zig-built dylib/exe that
# pulls in C++ against the Xcode 26+/27 SDKs still fails (the bundled libc++
# sub-compilation trips the SDK's math.h INFINITY / __need_infinity_nan
# handling, plus arm64e stub issues). Re-verified on Zig 0.16 (2026-08-23):
# this is not a 0.15-only limitation, so the emit stays off. Without it the
# unconditional dylib emit failed the whole cargo build on machines without
# an older Command Line Tools SDK even though the static archive builds fine.
ZIG_BUILD_ARGS=(
	-Dversion-string="$GHOSTTY_APP_VERSION"
	-Demit-lib-vt=true
	-Demit-lib-vt-shared=false
	-Demit-xcframework=false
	-Doptimize=ReleaseSafe
	--prefix "$PREFIX"
)

# See WRAPPER_DIR in macos-zig-sdk.sh.
if [[ -n "${WRAPPER_DIR:-}" ]]; then
	ZIG_BUILD_ARGS+=(--cache-poison=poisoned)
fi

exec "$ZIG" build "${ZIG_BUILD_ARGS[@]}"
