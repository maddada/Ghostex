#!/usr/bin/env bash
# Build the MIT-licensed macOS CoreAudio AudioServerPlugIn bundle:
#   GhostexMicrophone.driver
#
# Usage:
#   build.sh --out <path/to/GhostexMicrophone.driver> [--arch arm64|x86_64|universal] [--version 1.0.0] [--build-version 1] [--no-test]
#   build.sh --record-version <new-version>
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION_FILE="$SCRIPT_DIR/VERSION"
SOURCE_HASH_FILE="$SCRIPT_DIR/SOURCE_SHA256"
# Every file that affects the shipped GhostexMicrophone.driver bundle. Changing any of these
# requires bumping VERSION and refreshing SOURCE_SHA256 via `--record-version <new-version>`.
DRIVER_SOURCE_FILES=(
	GhostexMicrophoneDriver.h
	ring.h
	ring.c
	driver.c
	Info.plist.in
	LICENSE
	build.sh
)

OUT_BUNDLE=""
ARCH="$(uname -m)"
RUN_TESTS=1
RECORD_VERSION=""
CLI_VERSION=""
BUILD_VERSION=""

compute_source_hash() {
	(
		cd "$SCRIPT_DIR"
		/usr/bin/shasum -a 256 "${DRIVER_SOURCE_FILES[@]}"
	) | /usr/bin/shasum -a 256 | awk '{print $1}'
}

suggest_next_version() {
	local ver="$1"
	if [[ "$ver" =~ ^([0-9]+\.[0-9]+\.)([0-9]+)$ ]]; then
		echo "${BASH_REMATCH[1]}$((BASH_REMATCH[2] + 1))"
	elif [[ "$ver" =~ ^([0-9]+\.)([0-9]+)$ ]]; then
		echo "${BASH_REMATCH[1]}$((BASH_REMATCH[2] + 1))"
	else
		echo "${ver}.1"
	fi
}

read_recorded_stamp() {
	RECORDED_VERSION=""
	RECORDED_HASH=""
	if [[ -f "$SOURCE_HASH_FILE" ]]; then
		read -r RECORDED_VERSION RECORDED_HASH _ <"$SOURCE_HASH_FILE" || true
	fi
}

record_source_version() {
	local new_version="$1"
	if [[ ! "$new_version" =~ ^[0-9]+(\.[0-9]+){1,2}$ ]]; then
		echo "Invalid driver version '$new_version' (expected e.g. 1.0.1)." >&2
		exit 2
	fi
	local actual_hash
	actual_hash="$(compute_source_hash)"
	read_recorded_stamp
	if [[ -n "$RECORDED_VERSION" && -n "$RECORDED_HASH" ]]; then
		if [[ "$actual_hash" != "$RECORDED_HASH" && "$new_version" == "$RECORDED_VERSION" ]]; then
			local next_ver
			next_ver="$(suggest_next_version "$RECORDED_VERSION")"
			cat >&2 <<EOF
Refusing to record changed GhostexMicrophone.driver sources under the unchanged version $RECORDED_VERSION.
Installed drivers only prompt for an update when VERSION increases.
Run:
  apps/desktop/native/macos/ghostex-microphone/build.sh --record-version $next_ver
EOF
			exit 1
		fi
		if [[ "$new_version" != "$RECORDED_VERSION" ]]; then
			local highest
			highest="$(printf '%s\n%s\n' "$RECORDED_VERSION" "$new_version" | sort -V | tail -n 1)"
			if [[ "$highest" != "$new_version" ]]; then
				echo "Refusing to lower GhostexMicrophone.driver VERSION from $RECORDED_VERSION to $new_version." >&2
				exit 1
			fi
		fi
	fi
	printf '%s\n' "$new_version" >"$VERSION_FILE"
	printf '%s %s\n' "$new_version" "$actual_hash" >"$SOURCE_HASH_FILE"
	echo "Recorded GhostexMicrophone.driver version $new_version ($actual_hash)"
}

verify_source_version() {
	local file_version="$1"
	local actual_hash
	actual_hash="$(compute_source_hash)"
	read_recorded_stamp

	if [[ -z "$RECORDED_VERSION" || -z "$RECORDED_HASH" ]]; then
		cat >&2 <<EOF
Missing or invalid $SOURCE_HASH_FILE for GhostexMicrophone.driver.
Record the driver version and source hash with:
  apps/desktop/native/macos/ghostex-microphone/build.sh --record-version $file_version
EOF
		exit 1
	fi

	if [[ "$actual_hash" != "$RECORDED_HASH" && "$file_version" == "$RECORDED_VERSION" ]]; then
		local next_ver
		next_ver="$(suggest_next_version "$file_version")"
		cat >&2 <<EOF
GhostexMicrophone.driver source files changed while VERSION is still $file_version.
Installed drivers are only offered an update when VERSION changes.
Raise VERSION and update SOURCE_SHA256 with:
  apps/desktop/native/macos/ghostex-microphone/build.sh --record-version $next_ver
EOF
		exit 1
	fi

	if [[ "$actual_hash" != "$RECORDED_HASH" || "$file_version" != "$RECORDED_VERSION" ]]; then
		cat >&2 <<EOF
GhostexMicrophone.driver VERSION ($file_version) and SOURCE_SHA256 ($RECORDED_VERSION) do not match the current driver sources.
Record VERSION and SOURCE_SHA256 together with:
  apps/desktop/native/macos/ghostex-microphone/build.sh --record-version $file_version
EOF
		exit 1
	fi
}

while [[ $# -gt 0 ]]; do
	case "$1" in
	--out)
		OUT_BUNDLE="${2:-}"
		shift 2
		;;
	--arch)
		ARCH="${2:-}"
		shift 2
		;;
	--version)
		CLI_VERSION="${2:-}"
		shift 2
		;;
	--build-version)
		BUILD_VERSION="${2:-}"
		shift 2
		;;
	--record-version)
		RECORD_VERSION="${2:-}"
		shift 2
		;;
	--no-test)
		RUN_TESTS=0
		shift
		;;
	-h | --help)
		cat <<EOF
Usage:
  $0 --out <dir/GhostexMicrophone.driver> [--arch arm64|x86_64|universal] [--version <ver>] [--build-version <ver>] [--no-test]
  $0 --record-version <new-version>
EOF
		exit 0
		;;
	*)
		echo "Unknown option: $1" >&2
		exit 2
		;;
	esac
done

if [[ -n "$RECORD_VERSION" ]]; then
	record_source_version "$RECORD_VERSION"
	exit 0
fi

FILE_VERSION="$(tr -d '[:space:]' <"$VERSION_FILE")"
if [[ -z "$FILE_VERSION" ]]; then
	echo "Missing driver version in $VERSION_FILE" >&2
	exit 1
fi
verify_source_version "$FILE_VERSION"

VERSION="${CLI_VERSION:-$FILE_VERSION}"
if [[ -z "$BUILD_VERSION" ]]; then
	BUILD_VERSION="$VERSION"
fi

if [[ -z "$OUT_BUNDLE" ]]; then
	echo "Missing required --out <path/to/GhostexMicrophone.driver>" >&2
	exit 2
fi

SDK_PATH="$(xcrun --sdk macosx --show-sdk-path)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

compile_slice() {
	local slice_arch="$1"
	local slice_out="$2"
	xcrun clang \
		-std=c11 \
		-O2 \
		-Wall \
		-Wextra \
		-Werror \
		-fvisibility=hidden \
		-bundle \
		-target "${slice_arch}-apple-macos15.0" \
		-isysroot "$SDK_PATH" \
		-I"$SCRIPT_DIR" \
		-framework CoreFoundation \
		-o "$slice_out" \
		"$SCRIPT_DIR/driver.c" \
		"$SCRIPT_DIR/ring.c"
}

EXECUTABLE_TMP="$TMP_DIR/GhostexMicrophone"
if [[ "$ARCH" == "universal" ]]; then
	compile_slice arm64 "$TMP_DIR/GhostexMicrophone.arm64"
	compile_slice x86_64 "$TMP_DIR/GhostexMicrophone.x86_64"
	/usr/bin/lipo -create -output "$EXECUTABLE_TMP" \
		"$TMP_DIR/GhostexMicrophone.arm64" \
		"$TMP_DIR/GhostexMicrophone.x86_64"
else
	compile_slice "$ARCH" "$EXECUTABLE_TMP"
fi

# Verify no unexpected dylibs (an AudioServerPlugIn must not link CoreAudio client HAL).
FOREIGN_LIBS="$(otool -L "$EXECUTABLE_TMP" | awk '/^\t/ {print $1}' | grep -v -E '^(/System/Library/Frameworks/CoreFoundation\.framework/|/usr/lib/libSystem\.B\.dylib$)' || true)"
if [[ -n "$FOREIGN_LIBS" ]]; then
	echo "GhostexMicrophone linked unexpected libraries:" >&2
	echo "$FOREIGN_LIBS" >&2
	exit 1
fi

# Verify the CFPlugIn factory symbol is exported.
if ! nm -gU "$EXECUTABLE_TMP" | grep -q ' _GhostexMicrophoneDriverCreate$'; then
	echo "GhostexMicrophone did not export _GhostexMicrophoneDriverCreate" >&2
	exit 1
fi

# Run contract and multi-reader verification whenever the built bundle includes the host slice.
HOST_ARCH="$(uname -m)"
if [[ "$RUN_TESTS" == "1" ]] && [[ "$ARCH" == "$HOST_ARCH" || "$ARCH" == "universal" ]]; then
	TEST_BIN="$TMP_DIR/test_driver"
	xcrun clang \
		-std=c11 \
		-O2 \
		-Wall \
		-Wextra \
		-Werror \
		-isysroot "$SDK_PATH" \
		-I"$SCRIPT_DIR" \
		-framework CoreFoundation \
		-o "$TEST_BIN" \
		"$SCRIPT_DIR/test_driver.c"
	"$TEST_BIN" "$EXECUTABLE_TMP"
fi

STAGING="$TMP_DIR/GhostexMicrophone.driver"
mkdir -p "$STAGING/Contents/MacOS" "$STAGING/Contents/Resources"
install -m 755 "$EXECUTABLE_TMP" "$STAGING/Contents/MacOS/GhostexMicrophone"
install -m 644 "$SCRIPT_DIR/LICENSE" "$STAGING/Contents/Resources/LICENSE"

sed \
	-e "s|@VERSION@|${VERSION}|g" \
	-e "s|@BUILD_VERSION@|${BUILD_VERSION}|g" \
	"$SCRIPT_DIR/Info.plist.in" >"$STAGING/Contents/Info.plist"
/usr/bin/plutil -lint -s "$STAGING/Contents/Info.plist"

# Ad-hoc sign so the standalone bundle is valid even before Developer ID signing.
codesign --force --sign - "$STAGING" >/dev/null 2>&1

mkdir -p "$(dirname "$OUT_BUNDLE")"
rm -rf "$OUT_BUNDLE"
/usr/bin/ditto "$STAGING" "$OUT_BUNDLE"
echo "Built $OUT_BUNDLE ($ARCH)"
