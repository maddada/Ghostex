#!/usr/bin/env bash
# Build the standalone `ghostex-screen` helper (apps/screen-helper/, GPL-2.0-or-later because it
# links x264) and optionally copy it beside gxserver along with its third-party licence text.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
HELPER_DIR="$REPO_ROOT/apps/screen-helper"
TARGET_TRIPLE=""
DEST_BIN_DIR=""
PROFILE="release"
STATIC_LIBS=0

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
	--static-libs)
		STATIC_LIBS=1
		shift
		;;
	-h | --help)
		cat <<'EOF'
Usage: tooling/build-screen-helper.sh [--target <triple>] [--dest <dir>] [--debug] [--static-libs]

Builds apps/screen-helper (`ghostex-screen`), the standalone GPL-2.0-or-later
remote screen helper, and copies it (plus LICENSE.ghostex-screen and
LICENSE.voxl, and LICENSE.opus when Opus is linked statically) into --dest when
provided. SOURCES.ghostex-screen records the exact library versions in it.

On macOS x264 and Opus come from pkg-config (Homebrew: `brew install x264 opus
pkg-config`) and are linked statically, so the helper runs on a computer
without Homebrew; the build fails if it would load any library outside the
system's own.

On Linux x264 and Opus come from pkg-config as shared libraries, which suits a
local build. --static-libs (release packages) links their static archives
instead (Debian and Ubuntu: libx264-dev libopus-dev) and fails if the helper
would load anything but the C library.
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
	# Cargo treats --target as a cross build even when the libraries are already
	# the target architecture. pkg-config refuses that unless cross mode is allowed.
	# A native arm64 build passes aarch64-apple-darwin, where host and target match
	# and this flag does not change which libraries pkg-config selects.
	export PKG_CONFIG_ALLOW_CROSS=1
fi

# Ensure repo-local esbuild is discoverable by voxl-server's build.rs.
if [[ -z "${ESBUILD:-}" && -x "$REPO_ROOT/node_modules/.bin/esbuild" ]]; then
	export ESBUILD="$REPO_ROOT/node_modules/.bin/esbuild"
fi

# CDXC:RemoteScreen 2026-12-16 WHY: the macOS helper ships inside the app (GhostexScreen.app in the
# gxserver package, #1702), and a customer's Mac has no Homebrew x264 or Opus, so both are linked
# statically (pkg-config's static mode) and the Homebrew library folders voxl's build.rs writes as
# rpaths are removed. The check below refuses a binary that would still load a non-system library.
if [[ "$(uname -s)" == "Darwin" ]]; then
	export PKG_CONFIG_ALL_STATIC=1
	# Checked before building, so a release on the wrong computer fails at once.
	# A release must run on macOS 15: Homebrew on a newer macOS builds its static libraries for that
	# macOS (libopus.a for 26.0 on a macOS 26 computer), and nothing warns when they are linked into
	# a 15.0 helper. A local start runs the helper on the same computer, so only releases check.
	if [[ "${GHOSTEX_LOCAL_START:-0}" != "1" ]]; then
		for library in x264 opus; do
			archive="$(pkg-config --variable=libdir "$library")/lib$library.a"
			newest="$(otool -l "$archive" | awk '/ minos / { print $2 }' | sort -V | tail -n 1)"
			if [[ -n "$newest" && "$(printf '%s\n%s\n' "$newest" 15.0 | sort -V | tail -n 1)" != "15.0" ]]; then
				echo "$archive is built for macOS $newest; the helper must run on macOS 15.0. Build on macOS 15 (the release runner) or with libraries built for it." >&2
				exit 1
			fi
		done
	fi
fi

# CDXC:RemoteScreen 2026-12-17 WHY: no Linux release shipped the helper, and one that loads the
# build runner's libx264.so.163 starts on almost no other distribution (the number changes with
# every x264 release), so release packages link x264 and Opus statically. The pkg-config crate
# never links a library in /usr statically, so it is given copies of the archives in a folder of
# their own.
if [[ "$STATIC_LIBS" == "1" && "$(uname -s)" == "Linux" ]]; then
	STATIC_DIR="$(mktemp -d)"
	trap 'rm -rf "$STATIC_DIR"' EXIT
	for library in x264 opus; do
		archive="$(pkg-config --variable=libdir "$library" || true)/lib$library.a"
		if [[ ! -f "$archive" ]]; then
			echo "The static $library library is missing; a release helper needs it (Debian and Ubuntu: libx264-dev libopus-dev)." >&2
			exit 1
		fi
		cp "$archive" "$STATIC_DIR/"
		cat >"$STATIC_DIR/$library.pc" <<-EOF
			includedir=$(pkg-config --variable=includedir "$library")
			Name: $library
			Description: static $library for ghostex-screen
			Version: $(pkg-config --modversion "$library")
			Libs: -L$STATIC_DIR -l$library
			Libs.private: -lpthread -lm -ldl
			Cflags: $(pkg-config --cflags "$library")
		EOF
	done
	export X264_STATIC=1 OPUS_STATIC=1
	export PKG_CONFIG_PATH="$STATIC_DIR${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
fi

# From inside the crate, so its rust-toolchain.toml picks the compiler.
(cd "$HELPER_DIR" && "${CARGO:-cargo}" "${CARGO_ARGS[@]}")

# Cargo writes to CARGO_TARGET_DIR when it is set (a relative one counts from the crate).
TARGET_ROOT="${CARGO_TARGET_DIR:-$HELPER_DIR/target}"
if [[ "$TARGET_ROOT" != /* ]]; then
	TARGET_ROOT="$HELPER_DIR/$TARGET_ROOT"
fi
if [[ -n "$TARGET_TRIPLE" ]]; then
	BUILT_BIN="$TARGET_ROOT/$TARGET_TRIPLE/$PROFILE/ghostex-screen"
else
	BUILT_BIN="$TARGET_ROOT/$PROFILE/ghostex-screen"
fi

if [[ ! -x "$BUILT_BIN" ]]; then
	echo "Expected built helper at $BUILT_BIN" >&2
	exit 1
fi

if [[ "$(uname -s)" == "Darwin" ]]; then
	rpaths="$(otool -l "$BUILT_BIN" | awk '/cmd LC_RPATH/ { getline; getline; print $2 }')"
	if [[ -n "$rpaths" ]]; then
		while IFS= read -r rpath; do
			install_name_tool -delete_rpath "$rpath" "$BUILT_BIN"
		done <<<"$rpaths"
		# install_name_tool breaks the linker's ad-hoc signature; arm64 refuses to run unsigned code.
		codesign --force --sign - "$BUILT_BIN"
	fi
	foreign_libraries="$(otool -L "$BUILT_BIN" | tail -n +2 | awk '{ print $1 }' | grep -v -E '^(/usr/lib/|/System/Library/)' || true)"
	if [[ -n "$foreign_libraries" ]]; then
		echo "ghostex-screen would load libraries a customer's Mac does not have:" >&2
		echo "$foreign_libraries" >&2
		echo "Install static x264 and Opus (brew install x264 opus pkg-config) and build again." >&2
		exit 1
	fi
fi

if [[ "$STATIC_LIBS" == "1" && "$(uname -s)" == "Linux" ]]; then
	dynamic_section="$(readelf -d "$BUILT_BIN")"
	foreign_libraries="$(sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' <<<"$dynamic_section" |
		grep -v -E '^(libc|libm|libdl|libpthread|librt|libgcc_s|ld-linux[^/]*)\.so\.[0-9]+$' || true)"
	if [[ -n "$foreign_libraries" ]]; then
		echo "ghostex-screen would load libraries a customer's Linux may not have:" >&2
		echo "$foreign_libraries" >&2
		exit 1
	fi
fi

# The GPL asks for the source of exactly what ships, and x264 and Opus come from whatever version
# the build computer has, so each copy carries a record of them (LICENSE.ghostex-screen points here).
write_sources() {
	local commit config pointver opus library package
	commit="$(git -C "$REPO_ROOT" rev-parse HEAD)"
	config="$(pkg-config --variable=includedir x264)/x264_config.h"
	# Ends in the commit x264 was built from: "0.165.3222 b35605a".
	pointver="$(sed -n 's/^#define X264_POINTVER "\(.* .*\)"$/\1/p' "$config")"
	opus="$(pkg-config --modversion opus)"
	if [[ -z "$pointver" ]]; then
		echo "$config does not say which x264 this is." >&2
		return 1
	fi
	cat >"$1" <<-EOF
		This copy of ghostex-screen was built from:
		ghostex-screen: https://github.com/maddada/Ghostex/tree/$commit/apps/screen-helper
		Rust crates: the versions in Cargo.lock there, from https://crates.io
		x264 ${pointver% *}: https://code.videolan.org/videolan/x264/-/tree/${pointver##* }
		Opus $opus: https://github.com/xiph/opus/tree/v$opus
	EOF
	for library in x264 opus; do
		if [[ "$(uname -s)" == "Darwin" ]]; then
			echo "$library was built by Homebrew: https://github.com/Homebrew/homebrew-core/blob/HEAD/Formula/${library:0:1}/$library.rb" >>"$1"
		elif [[ "$STATIC_LIBS" == "1" ]]; then
			# shellcheck disable=SC2016 # dpkg-query's own placeholders
			package="$(dpkg-query -W -f='${source:Package}/${source:Version}' "lib$library-dev")"
			echo "$library was built by the distribution, with its changes: https://launchpad.net/ubuntu/+source/$package" >>"$1"
		fi
	done
}

if [[ -n "$DEST_BIN_DIR" ]]; then
	mkdir -p "$DEST_BIN_DIR"
	install -p -m 755 "$BUILT_BIN" "$DEST_BIN_DIR/ghostex-screen"
	install -p -m 644 "$HELPER_DIR/LICENSE" "$DEST_BIN_DIR/LICENSE.ghostex-screen"
	install -p -m 644 "$HELPER_DIR/vendor/voxl-server-0.4.0/LICENSE" "$DEST_BIN_DIR/LICENSE.voxl"
	if [[ "$(uname -s)" == "Darwin" ]]; then
		# Opus (BSD) is linked into the macOS helper, so its notice ships with it.
		install -p -m 644 "$(pkg-config --variable=prefix opus)/COPYING" "$DEST_BIN_DIR/LICENSE.opus"
	elif [[ "$STATIC_LIBS" == "1" ]]; then
		install -p -m 644 /usr/share/doc/libopus-dev/copyright "$DEST_BIN_DIR/LICENSE.opus"
	fi
	write_sources "$DEST_BIN_DIR/SOURCES.ghostex-screen"
	echo "Staged ghostex-screen at $DEST_BIN_DIR/ghostex-screen"
else
	echo "$BUILT_BIN"
fi
