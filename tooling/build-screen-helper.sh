#!/usr/bin/env bash
# Build the standalone `ghostex-screen` helper (apps/screen-helper/, GPL-2.0-or-later because it
# links x264) and optionally copy it beside gxserver along with its third-party licence text.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
HELPER_DIR="$REPO_ROOT/apps/screen-helper"
TARGET_TRIPLE=""
DEST_BIN_DIR=""
PROFILE="release"

while [[ $# -gt 0 ]]; do
	case "$1" in
	--target)
		TARGET_TRIPLE="${2:-}"
		shift 2
		;;
	--dest)
		DEST_BIN_DIR="${2:-}"
		shift 2
		;;
	--debug)
		PROFILE="debug"
		shift
		;;
	-h | --help)
		cat <<'EOF'
Usage: tooling/build-screen-helper.sh [--target <triple>] [--dest <dir>] [--debug]

Builds apps/screen-helper (`ghostex-screen`), the standalone GPL-2.0-or-later
remote screen helper, and copies it (plus LICENSE.ghostex-screen) into --dest
when provided.
EOF
		exit 0
		;;
	*)
		echo "Unknown option: $1" >&2
		exit 1
		;;
	esac
done

CARGO_ARGS=(build --manifest-path "$HELPER_DIR/Cargo.toml" --bin ghostex-screen)
if [[ "$PROFILE" == "release" ]]; then
	CARGO_ARGS+=(--release)
fi
if [[ -n "$TARGET_TRIPLE" ]]; then
	CARGO_ARGS+=(--target "$TARGET_TRIPLE")
fi

# Ensure repo-local esbuild is discoverable by voxl-server's build.rs.
if [[ -z "${ESBUILD:-}" && -x "$REPO_ROOT/node_modules/.bin/esbuild" ]]; then
	export ESBUILD="$REPO_ROOT/node_modules/.bin/esbuild"
fi

cargo "${CARGO_ARGS[@]}"

if [[ -n "$TARGET_TRIPLE" ]]; then
	BUILT_BIN="$HELPER_DIR/target/$TARGET_TRIPLE/$PROFILE/ghostex-screen"
else
	BUILT_BIN="$HELPER_DIR/target/$PROFILE/ghostex-screen"
fi

if [[ ! -x "$BUILT_BIN" ]]; then
	echo "Expected built helper at $BUILT_BIN" >&2
	exit 1
fi

if [[ -n "$DEST_BIN_DIR" ]]; then
	mkdir -p "$DEST_BIN_DIR"
	install -m 755 "$BUILT_BIN" "$DEST_BIN_DIR/ghostex-screen"
	install -m 644 "$HELPER_DIR/vendor/voxl-server-0.4.0/LICENSE" "$DEST_BIN_DIR/LICENSE.voxl"
	echo "Staged ghostex-screen at $DEST_BIN_DIR/ghostex-screen"
else
	echo "$BUILT_BIN"
fi
