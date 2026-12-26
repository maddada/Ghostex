#!/usr/bin/env bash
set -euo pipefail

export MACOSX_DEPLOYMENT_TARGET=15.0

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GPUI_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$GPUI_DIR/../.." && pwd)"
APP_NAME="${GHOSTEX_GPUI_APP_NAME:-Ghostex}"
# CDXC:Release 2026-06-28-16:18:
# GPUI source and packaged helper identity should no longer carry the historical phase label. Use one stable GPUI bundle id so CEF helper bundle ids and the lid-sleep helper label match the app's current product identity.
GPUI_BUNDLE_ID="${GHOSTEX_GPUI_BUNDLE_ID:-com.madda.ghostex.gpui}"
GPUI_LID_SLEEP_HELPER_LABEL="$GPUI_BUNDLE_ID.LidSleepHelper"
# Only the installed app's build carries the document and URL claims (CDXC:OsIntegration
# 2026-11-30 at GHOSTEX_GPUI_OPEN_WITH_CLAIMS below). Keep the complete staging
# bundle below a .noindex ancestor so Spotlight does not make it known to Launch
# Services before it is installed or put in a DMG.
APP_BUILD_DIR="$GPUI_DIR/build/macos.noindex"
APP_PATH="$APP_BUILD_DIR/$APP_NAME.app"

# CDXC:Build 2026-11-03 WHY:
# Isolated builds stage into their own Ghostex-N.app but share one build-cache folder. A stamp for something staged inside the bundle must be per bundle, otherwise a build of Ghostex-3.app marks the new CEF framework as staged and the next build of Ghostex.app skips the copy and ships the old one.
bundle_stamp_key() {
	printf '%s-%s\n' "$1" "$(md5 -q -s "$APP_PATH")"
}
RUN_APP=0
SOUND_SRC_DIR="$REPO_ROOT/media/sounds"
SOUND_DEST_DIR="$APP_PATH/Contents/Resources/sidebar/sounds"
CLI_DIR="$APP_PATH/Contents/Resources/CLI"
WEB_DIR="$APP_PATH/Contents/Resources/Web"
WEB_SOURCE_DIR="$GPUI_DIR/runtime/macos/Web"
WEB_BIN_SOURCE_DIR="$WEB_SOURCE_DIR/bin"
GXSERVER_SOURCE_DIR="$WEB_SOURCE_DIR/gxserver"
APP_ICON_SOURCE_SET="$GPUI_DIR/resources/AppIcon.appiconset"
APP_ICON_DEST="$APP_PATH/Contents/Resources/AppIcon.icns"
LID_SLEEP_HELPER_SOURCE_DIR="$GPUI_DIR/native/macos/lid-sleep-helper"
LID_SLEEP_HELPER_BUILD_DIR="$GPUI_DIR/build/macos-lid-sleep-helper"
GHOSTEX_EDITOR_BUILD_SCRIPT="$REPO_ROOT/apps/editor/scripts/build-editor-app.sh"
GHOSTEX_EDITOR_APP_SOURCE="$REPO_ROOT/apps/editor/dist/GhostexEditor.app"
GHOSTEX_EDITOR_APP_DEST="$APP_PATH/Contents/Resources/GhostexEditor.app"
GHOSTEX_MICROPHONE_SOURCE_DIR="$GPUI_DIR/native/macos/ghostex-microphone"
GHOSTEX_MICROPHONE_DRIVER_DEST="$APP_PATH/Contents/Resources/GhostexMicrophone.driver"
GHOSTEX_REMOTE_GXSERVER_LINUX_X64_DEFAULT_PACKAGE="$REPO_ROOT/build/remote-gxserver-linux/x64/package"
GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_DEFAULT_PACKAGE="$REPO_ROOT/build/remote-gxserver-linux/arm64/package"
GHOSTEX_REMOTE_GXSERVER_LINUX_X64_STAGED_PACKAGE="$WEB_SOURCE_DIR/gxserver-linux-x64"
GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_STAGED_PACKAGE="$WEB_SOURCE_DIR/gxserver-linux-arm64"
GHOSTEX_REMOTE_GXSERVER_LINUX_X64_PACKAGE="${GHOSTEX_REMOTE_GXSERVER_LINUX_X64_PACKAGE:-}"
GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_PACKAGE="${GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_PACKAGE:-}"
GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES="${GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES:-0}"
GHOSTEX_ON_DEMAND_ASSETS="${GHOSTEX_ON_DEMAND_ASSETS:-0}"
GHOSTEX_GPUI_USE_PREBUILT_RUST="${GHOSTEX_GPUI_USE_PREBUILT_RUST:-0}"
# Set by `cargo xtask start`. Local starts stage into the existing bundle and
# compile the app crate incrementally; release packaging leaves it unset.
GHOSTEX_LOCAL_START="${GHOSTEX_LOCAL_START:-0}"
case "$(printf '%s' "$GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES" | tr '[:upper:]' '[:lower:]')" in
1 | true | yes | on)
	GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES=1
	;;
*)
	GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES=0
	;;
esac
case "$(printf '%s' "$GHOSTEX_ON_DEMAND_ASSETS" | tr '[:upper:]' '[:lower:]')" in
1 | true | yes | on)
	GHOSTEX_ON_DEMAND_ASSETS=1
	;;
*)
	GHOSTEX_ON_DEMAND_ASSETS=0
	;;
esac
case "$(printf '%s' "$GHOSTEX_GPUI_USE_PREBUILT_RUST" | tr '[:upper:]' '[:lower:]')" in
1 | true | yes | on)
	GHOSTEX_GPUI_USE_PREBUILT_RUST=1
	;;
*)
	GHOSTEX_GPUI_USE_PREBUILT_RUST=0
	;;
esac

# Versioning: Sparkle compares CFBundleVersion, so packaged GPUI builds carry
# the same semver-derived numeric build value scheme as the macOS app
# (release-shared.mjs releaseBuildVersion). Defaults come from the repo
# package.json version; release automation passes both explicitly.
GHOSTEX_GPUI_MARKETING_VERSION="${GHOSTEX_GPUI_MARKETING_VERSION:-}"
GHOSTEX_GPUI_BUILD_VERSION="${GHOSTEX_GPUI_BUILD_VERSION:-}"

# Sparkle auto-update: the framework is staged only when the caller points
# GHOSTEX_GPUI_SPARKLE_FRAMEWORK at a Sparkle.framework, which release
# packaging (tooling/release-gpui/macos.sh) always does together with
# GHOSTEX_REQUIRE_SPARKLE=1. Local `cargo xtask start` bundles carry no updater.
# CDXC:Release 2026-09-04 DECISION:
# User: installing a published update from the titlebar of a local dev build
# replaced that build with the release bundle and broke the launch. Dev builds
# must never offer or install Sparkle updates. The script used to pick up
# Sparkle.framework from leftover SwiftPM artifacts of the removed macOS Swift
# app (build/*/SourcePackages), which is how the dev bundle got an updater;
# that implicit lookup is gone on purpose.
GHOSTEX_GPUI_SPARKLE_FRAMEWORK="${GHOSTEX_GPUI_SPARKLE_FRAMEWORK:-}"
GHOSTEX_GPUI_SPARKLE_FEED_URL="${GHOSTEX_GPUI_SPARKLE_FEED_URL:-https://raw.githubusercontent.com/maddada/Ghostex/main/appcast.xml}"
GHOSTEX_GPUI_SPARKLE_PUBLIC_ED_KEY="${GHOSTEX_GPUI_SPARKLE_PUBLIC_ED_KEY:-AGWDPeMqfhmbjt8Pbk+VTC9fDfXAYq+cZoLGCYuGn70=}"
GHOSTEX_REQUIRE_SPARKLE="${GHOSTEX_REQUIRE_SPARKLE:-0}"
case "$(printf '%s' "$GHOSTEX_REQUIRE_SPARKLE" | tr '[:upper:]' '[:lower:]')" in
1 | true | yes | on)
	GHOSTEX_REQUIRE_SPARKLE=1
	;;
*)
	GHOSTEX_REQUIRE_SPARKLE=0
	;;
esac

# Signing: release builds pass the Developer ID identity; notarization is
# opt-in and uses the same notarytool keychain profile as the macOS release
# pipeline. GHOSTEX_GPUI_SIGN_IDENTITY=- forces ad-hoc signing.
#
# CDXC:Build 2026-09-22 WHY:
# An unset identity used to mean ad-hoc, so a packager run outside `cargo xtask start` (an agent working around a failed start built the bundle here and hand-installed it with ditto and mv) shipped an ad-hoc app, whose designated requirement is its cdhash, so macOS forgot the app's folder permissions and asked again after every rebuild.
# The local start records the certificate it signs with per computer (tooling/xtask/src/codesign.rs); an unset identity now means that certificate when the record exists, and ad-hoc only on a computer that has never signed with one. A certificate that cannot sign from this shell fails the build instead of degrading it.
GHOSTEX_GPUI_SIGN_IDENTITY="${GHOSTEX_GPUI_SIGN_IDENTITY:-}"
if [[ -z "$GHOSTEX_GPUI_SIGN_IDENTITY" ]]; then
	remembered_identity_state_root="$HOME/.local/state"
	if [[ "${XDG_STATE_HOME:-}" == /* ]]; then
		remembered_identity_state_root="$XDG_STATE_HOME"
	fi
	remembered_identity_file="$remembered_identity_state_root/ghostex/local-start/macos-code-sign-identity"
	if [[ -s "$remembered_identity_file" ]]; then
		GHOSTEX_GPUI_SIGN_IDENTITY="$(head -n 1 "$remembered_identity_file")"
		# A local certificate signs without a secure timestamp: the release
		# pipeline sets the flag explicitly, and Apple's timestamp server is
		# slow or unreachable offline.
		GHOSTEX_GPUI_SIGN_TIMESTAMP_FLAG="${GHOSTEX_GPUI_SIGN_TIMESTAMP_FLAG:---timestamp=none}"
		export GHOSTEX_GPUI_SIGN_TIMESTAMP_FLAG
		echo "Signing with this computer's local-start identity: $GHOSTEX_GPUI_SIGN_IDENTITY"
	fi
fi
GHOSTEX_GPUI_NOTARIZE="${GHOSTEX_GPUI_NOTARIZE:-0}"
case "$(printf '%s' "$GHOSTEX_GPUI_NOTARIZE" | tr '[:upper:]' '[:lower:]')" in
1 | true | yes | on)
	GHOSTEX_GPUI_NOTARIZE=1
	;;
*)
	GHOSTEX_GPUI_NOTARIZE=0
	;;
esac
GHOSTEX_NOTARY_PROFILE="${GHOSTEX_NOTARY_PROFILE:-notarytool-profile}"

# CDXC:Notifications 2026-06-24-12:10:
# Packaged GPUI Settings must preview completion sounds and run test-agent-completion from the same trusted bundle path used by the runtime lookup. Keep the packaged asset set explicit and copy only repository-owned MP3s into Contents/Resources/sidebar/sounds so React-provided values cannot expand playback to arbitrary paths.
# copy.mp3 is the Clipboard copy sound (gpui_play_copy_sound) and not-moving.mp3 the stuck-session sound (gpui_play_not_moving_sound), resolved through the same bundled-sound lookup.
completion_sound_assets=(
	arcade.mp3
	copy.mp3
	arcadeboost.mp3
	coin-collect.mp3
	confirmation-001.mp3
	confirmation-002.mp3
	confirmation-003.mp3
	confirmation-004.mp3
	flawless-victory.mp3
	glass.mp3
	glimmer.mp3
	high-down.mp3
	high-up.mp3
	low-three-tone.mp3
	not-moving.mp3
	phaser-up-5.mp3
	ping.mp3
	pingdouble.mp3
	power-up-5.mp3
	power-up-6.mp3
	power-up-8.mp3
	shamisen.mp3
	shamisenreverb.mp3
	three-tone-1.mp3
	three-tone-2.mp3
	tone-1.mp3
	two-tone-1.mp3
	two-tone-2.mp3
	voiceover-pack-female-congratulations.mp3
	voiceover-pack-female-mission-completed.mp3
	voiceover-pack-male-mission-completed.mp3
	voiceover-pack-male-you-win.mp3
	zap-two-tone.mp3
)

bundled_cli_skill_assets=(
	# CDXC:AgentSkills 2026-11-20: Ghostex's own skills are retired for CLI help (Q4262); only `ghostex` ships.
	ghostex
)

validate_completion_sound_assets() {
	local missing=0
	local asset

	if [[ ! -d "$SOUND_SRC_DIR" ]]; then
		echo "Missing GPUI completion sound source directory: $SOUND_SRC_DIR" >&2
		exit 1
	fi

	for asset in "${completion_sound_assets[@]}"; do
		if [[ ! -f "$SOUND_SRC_DIR/$asset" ]]; then
			echo "Missing GPUI completion sound asset: $SOUND_SRC_DIR/$asset" >&2
			missing=1
		fi
	done

	if [[ "$missing" == "1" ]]; then
		echo "Run \`cargo xtask start\` from the repo root so GPUI-owned shared resources are refreshed before packaging." >&2
		exit 1
	fi
}

validate_cli_resources() {
	local missing=0
	local skill_name

	# CDXC:Cli 2026-07-13: the public CLI is the native `ghostex`
	# binary staged inside the app-owned gxserver package (no Node module or
	# shell launcher sources are needed anymore).
	if [[ ! -x "$GXSERVER_SOURCE_DIR/bin/ghostex" ]]; then
		echo "Missing GPUI CLI binary: $GXSERVER_SOURCE_DIR/bin/ghostex (run cargo xtask start to refresh shared resources)" >&2
		missing=1
	fi

	for skill_name in "${bundled_cli_skill_assets[@]}"; do
		if [[ ! -f "$REPO_ROOT/skills/$skill_name/SKILL.md" ]]; then
			echo "Missing GPUI bundled CLI skill: $REPO_ROOT/skills/$skill_name/SKILL.md" >&2
			missing=1
		fi
	done

	if [[ "$missing" == "1" ]]; then
		exit 1
	fi
}

validate_source_runtime_resources() {
	local missing=0

	if [[ "$GHOSTEX_ON_DEMAND_ASSETS" == "1" ]]; then
		if [[ ! -f "$WEB_SOURCE_DIR/on-demand-resources.json" ]]; then
			echo "Missing sealed GPUI on-demand component manifest: $WEB_SOURCE_DIR/on-demand-resources.json" >&2
			missing=1
		fi
	elif [[ "${GHOSTEX_LOCAL_START:-0}" == "1" && ! -f "$WEB_SOURCE_DIR/code-server/out/node/entry.js" ]]; then
		# CDXC:Build 2026-08-09:
		# prepare-macos-runtime.sh already treats a missing code-server checkout
		# as an optional skip for local starts ("Skipping optional Source
		# editor"), so failing here on the runtime it deliberately did not stage
		# made a local dev build impossible without a full VS Code build. The
		# Source tab is the only thing absent from such a build.
		# Keyed on the entrypoint, not the directory: prepare stages the bundled
		# Node runtime into code-server/lib/node even when no checkout exists,
		# so the directory is always present and proves nothing.
		echo "Local start without a staged Source runtime: skipping Source validation." >&2
	else
		# Development/bundled builds retain the complete self-contained Source
		# runtime and validate its own lib/node beside the entrypoint.
		for required_path in \
			"$WEB_SOURCE_DIR/code-server/lib/node" \
			"$WEB_SOURCE_DIR/code-server/out/node/entry.js" \
			"$WEB_SOURCE_DIR/code-server/lib/vscode/package.json" \
			"$WEB_SOURCE_DIR/code-server/lib/vscode/out/server-main.js" \
			"$WEB_SOURCE_DIR/code-server/lib/vscode/extensions/git/node_modules/@vscode/fs-copyfile/build/Release/vscode_fs.node"; do
			if [[ ! -e "$required_path" ]]; then
				echo "Missing GPUI bundled Source runtime resource: $required_path" >&2
				missing=1
			fi
		done
	fi

	if [[ "$missing" == "1" ]]; then
		exit 1
	fi
}

validate_local_gxserver_runtime_resources() {
	local missing=0
	local required_path executable_path

	# CDXC:Build 2026-07-08-04:55:
	# `cargo xtask start` refreshes apps/desktop/runtime/macos/Web through the GPUI-owned
	# shared-resource build, then this packager seals the
	# app-owned gxserver package into the GPUI bundle. Runtime should resolve
	# Contents/Resources/Web/gxserver first instead of depending on the main
	# Ghostex.app install or source-tree daemon paths.
	for required_path in \
		"bin/zmx" \
		"gxserver/bin/gxserver" \
		"gxserver/bin/ghostex" \
		"gxserver/bin/zmx" \
		"gxserver/build-identity.json"; do
		if [[ ! -e "$WEB_SOURCE_DIR/$required_path" ]]; then
			echo "Missing GPUI local gxserver resource: $WEB_SOURCE_DIR/$required_path" >&2
			missing=1
		fi
	done

	for executable_path in \
		"$WEB_BIN_SOURCE_DIR/zmx" \
		"$GXSERVER_SOURCE_DIR/bin/gxserver" \
		"$GXSERVER_SOURCE_DIR/bin/zmx"; do
		if [[ ! -x "$executable_path" ]]; then
			echo "GPUI local gxserver resource is not executable: $executable_path" >&2
			missing=1
		fi
	done

	if [[ "$missing" == "1" ]]; then
		exit 1
	fi
}

# CDXC:Build 2026-08-10:
# Local cargo builds invoke cef-dll-sys, whose CMake setup selects the Ninja
# generator unconditionally but reports a generic "build program not found"
# error that is easy to misread as a compiler or CEF issue. Fail up front with
# an actionable message instead of letting the Cargo build stall and fail.
validate_build_toolchain_dependencies() {
	local missing=0

	if ! command -v ninja >/dev/null 2>&1; then
		echo "Required build tool 'ninja' was not found on PATH." >&2
		echo "The cef-dll-sys crate drives CMake with the Ninja generator; without it the CEF build fails late." >&2
		echo "Install it with: brew install ninja" >&2
		missing=1
	fi
	if ! command -v cmake >/dev/null 2>&1; then
		echo "Required build tool 'cmake' was not found on PATH." >&2
		echo "The cef-dll-sys crate requires CMake to configure the bundled CEF sources." >&2
		echo "Install it with: brew install cmake" >&2
		missing=1
	fi

	if [[ "$missing" == "1" ]]; then
		exit 1
	fi

	# The CEF build script compiles Metal shaders, so the Metal toolchain must
	# be present even for host-only local builds. When Rust binaries were already
	# compiled in the parallel start step, Metal shaders already built cleanly.
	if [[ "$GHOSTEX_GPUI_USE_PREBUILT_RUST" != "1" ]]; then
		if ! xcrun --sdk macosx --find metal >/dev/null 2>&1; then
			echo "The macOS Metal toolchain is not installed; the CEF build cannot compile its shaders." >&2
			echo "Install it with: xcodebuild -downloadComponent MetalToolchain" >&2
			exit 1
		fi
	fi
}

# CDXC:Build 2026-08-10:
# apps/desktop/build.rs links the repo-local GhosttyKit static archive by exact path
# (apps/desktop/build.rs links .dependencies/ghostty/macos/GhosttyKit.xcframework/.../ghostty-internal.a).
# The dev path never builds it; the release pipeline does. Detecting the absence
# up front avoids a long Rust compile that only fails at link time.
validate_ghosttykit_archive() {
	local ghostty_kit="$REPO_ROOT/.dependencies/ghostty/macos/GhosttyKit.xcframework/macos-arm64_x86_64"
	if [[ "$GHOSTEX_GPUI_USE_PREBUILT_RUST" == "1" && -f "$ghostty_kit/Headers/ghostty.h" && -f "$ghostty_kit/ghostty-internal.a" ]]; then
		return 0
	fi
	# Existing checkouts may still have an archive built before the shader API.
	# Read the target slice's exported symbols so we fail before the Rust link.
	local has_shader_api=0
	if [[ -f "$ghostty_kit/ghostty-internal.a" ]] &&
		xcrun nm -arch "$GHOSTEX_MACOS_ARCH" -g -U "$ghostty_kit/ghostty-internal.a" 2>/dev/null |
		awk '$NF == "_ghostty_custom_shader_load_msl" { found = 1 } END { exit !found }'; then
		has_shader_api=1
	fi
	if [[ ! -f "$ghostty_kit/Headers/ghostty.h" || "$has_shader_api" != "1" ]]; then
		echo "Missing or outdated repo-local GhosttyKit static archive: $ghostty_kit" >&2
		echo "gpui/build.rs links this archive by exact path; the dev build does not build it." >&2
		local zig_hint
		# shellcheck source=../../../tooling/zig-toolchain.sh
		zig_hint="$(source "$REPO_ROOT/tooling/zig-toolchain.sh" && ghostex_find_zig "$REPO_ROOT" 2>/dev/null || echo zig)"
		echo "Build it from the vendored Ghostty source with:" >&2
		echo "  (cd \"$REPO_ROOT/.dependencies/ghostty\" && ZIG=\"$zig_hint\" && \\" >&2
		echo "     env DEVELOPER_DIR=\"\$(xcode-select -p)\" \\" >&2
		echo "       SDKROOT=\"\$(DEVELOPER_DIR=\"\$(xcode-select -p)\" xcrun --sdk macosx --show-sdk-path)\" \\" >&2
		echo "       GHOSTTY_METAL_DEVELOPER_DIR=\"\$(xcode-select -p)\" \\" >&2
		echo "       \"\$ZIG\" build -Demit-xcframework -Dxcframework-target=universal -Demit-macos-app=false -Doptimize=ReleaseSafe)" >&2
		echo "Requires the Zig the vendored Ghostty pins (\`mise install zig@<series>.0\`; see tooling/zig-toolchain.sh) and the Metal toolchain." >&2
		exit 1
	fi
}

run_developer_xcrun() {
	local developer_dir="$1"
	shift
	if [[ -n "$developer_dir" ]]; then
		DEVELOPER_DIR="$developer_dir" xcrun "$@"
	else
		xcrun "$@"
	fi
}

developer_macos_sdk_path() {
	local developer_dir="$1"
	run_developer_xcrun "$developer_dir" --sdk macosx --show-sdk-path
}

gpui_lid_sleep_helper_swift_supported() {
	local developer_dir="$1"
	local swift_target="$2"
	local sdk_path

	sdk_path="$(developer_macos_sdk_path "$developer_dir" 2>/dev/null)" || return 1
	if [[ ! -d "$sdk_path" ]]; then
		return 1
	fi

	if [[ -n "$developer_dir" ]]; then
		DEVELOPER_DIR="$developer_dir" SDKROOT="$sdk_path" xcrun swiftc \
			-target "$swift_target" \
			-sdk "$sdk_path" \
			-typecheck \
			"$LID_SLEEP_HELPER_SOURCE_DIR/Shared/GhostexLidSleepHelperProtocol.swift" \
			"$LID_SLEEP_HELPER_SOURCE_DIR/GhostexLidSleepHelper/main.swift" \
			>/dev/null 2>&1
	else
		SDKROOT="$sdk_path" xcrun swiftc \
			-target "$swift_target" \
			-sdk "$sdk_path" \
			-typecheck \
			"$LID_SLEEP_HELPER_SOURCE_DIR/Shared/GhostexLidSleepHelperProtocol.swift" \
			"$LID_SLEEP_HELPER_SOURCE_DIR/GhostexLidSleepHelper/main.swift" \
			>/dev/null 2>&1
	fi
}

resolve_gpui_lid_sleep_helper_swift_developer_dir() {
	local swift_target="$1"
	local candidate
	local active_developer_dir
	local checked_developer_dirs=""

	if [[ -n "${GHOSTEX_GPUI_SWIFT_DEVELOPER_DIR:-}" ]]; then
		if gpui_lid_sleep_helper_swift_supported "$GHOSTEX_GPUI_SWIFT_DEVELOPER_DIR" "$swift_target"; then
			printf '%s\n' "$GHOSTEX_GPUI_SWIFT_DEVELOPER_DIR"
			return
		fi
		echo "GHOSTEX_GPUI_SWIFT_DEVELOPER_DIR does not provide a Swift compiler and macOS SDK that can build the GPUI lid-sleep helper: $GHOSTEX_GPUI_SWIFT_DEVELOPER_DIR" >&2
		exit 1
	fi

	if [[ -n "${DEVELOPER_DIR:-}" ]]; then
		if gpui_lid_sleep_helper_swift_supported "$DEVELOPER_DIR" "$swift_target"; then
			printf '%s\n' "$DEVELOPER_DIR"
			return
		fi
		echo "DEVELOPER_DIR does not provide a Swift compiler and macOS SDK that can build the GPUI lid-sleep helper: $DEVELOPER_DIR" >&2
		exit 1
	fi

	active_developer_dir="$(xcode-select -p 2>/dev/null || true)"
	for candidate in \
		"$active_developer_dir" \
		"/Applications/Xcode.app/Contents/Developer" \
		"/Applications/Xcode-beta.app/Contents/Developer"; do
		if [[ -z "$candidate" || ! -d "$candidate" ]]; then
			continue
		fi
		case "$checked_developer_dirs" in
		*"
$candidate
"*)
			continue
			;;
		esac
		checked_developer_dirs="$checked_developer_dirs
$candidate
"
		if gpui_lid_sleep_helper_swift_supported "$candidate" "$swift_target"; then
			printf '%s\n' "$candidate"
			return
		fi
	done

	echo "Could not find a Swift compiler and macOS SDK pair that can build the GPUI lid-sleep helper." >&2
	echo "Install or select a matching Xcode, or set GHOSTEX_GPUI_SWIFT_DEVELOPER_DIR to a valid Contents/Developer path." >&2
	exit 1
}

build_gpui_lid_sleep_helper() {
	local helper_build_dir="$LID_SLEEP_HELPER_BUILD_DIR/$GHOSTEX_MACOS_ARCH"
	local helper_binary="$helper_build_dir/$GPUI_LID_SLEEP_HELPER_LABEL"
	local helper_info_plist="$helper_build_dir/Info.plist"
	local swift_target="$GHOSTEX_MACOS_ARCH-apple-macos15.0"
	local helper_swift_developer_dir
	local helper_sdk_path
	local helper_digest

	# CDXC:Build 2026-09-04 WHY:
	# The helper was wiped and recompiled with swiftc on every start, toolchain
	# probing included, although its two sources rarely change. Skip the build
	# when sources, target, versions and toolchain selection match the last one.
	helper_digest="$(fingerprint_inputs \
		--value "gpui-lid-sleep-helper-v1" \
		--value "target=$swift_target" \
		--value "label=$GPUI_LID_SLEEP_HELPER_LABEL" \
		--value "version=$GPUI_MARKETING_VERSION/$GPUI_BUILD_VERSION" \
		--value "developer=${GHOSTEX_GPUI_SWIFT_DEVELOPER_DIR:-}|${DEVELOPER_DIR:-}|$(xcode-select -p 2>/dev/null || true)" \
		--value "swift=$(xcrun swiftc --version 2>/dev/null | head -n 1 || true)" \
		--path "$LID_SLEEP_HELPER_SOURCE_DIR/Shared/GhostexLidSleepHelperProtocol.swift" \
		--path "$LID_SLEEP_HELPER_SOURCE_DIR/GhostexLidSleepHelper/main.swift")"
	if cache_matches "gpui-lid-sleep-helper-$GHOSTEX_MACOS_ARCH" "$helper_digest" "$helper_binary" "$helper_info_plist" &&
		[[ -x "$helper_binary" ]]; then
		echo "GPUI lid-sleep helper is current; skipping Swift build." >&2
		printf '%s\n' "$helper_binary"
		return 0
	fi

	# CDXC:KeepAwake 2026-06-26-00:09:
	# Packaged GPUI closed-lid Keep Awake must ship the real Swift privileged helper under the GPUI helper label. Build from the native app's reviewed helper/protocol sources with an embedded helper bundle id so GPUI installs the same narrow XPC daemon instead of a stub or direct pmset path.
	rm -rf "$helper_build_dir"
	mkdir -p "$helper_build_dir"
	cat >"$helper_info_plist" <<EOF_HELPER_PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleExecutable</key>
	<string>$GPUI_LID_SLEEP_HELPER_LABEL</string>
	<key>CFBundleIdentifier</key>
	<string>$GPUI_LID_SLEEP_HELPER_LABEL</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>$GPUI_LID_SLEEP_HELPER_LABEL</string>
	<key>CFBundlePackageType</key>
	<string>BNDL</string>
	<key>CFBundleShortVersionString</key>
	<string>$GPUI_MARKETING_VERSION</string>
	<key>CFBundleVersion</key>
	<string>$GPUI_BUILD_VERSION</string>
	<key>LSMinimumSystemVersion</key>
	<string>15.0</string>
</dict>
</plist>
EOF_HELPER_PLIST
	helper_swift_developer_dir="$(resolve_gpui_lid_sleep_helper_swift_developer_dir "$swift_target")"
	helper_sdk_path="$(developer_macos_sdk_path "$helper_swift_developer_dir")"
	echo "Building GPUI lid-sleep helper with $helper_swift_developer_dir and $helper_sdk_path" >&2
	if ! DEVELOPER_DIR="$helper_swift_developer_dir" SDKROOT="$helper_sdk_path" xcrun swiftc \
		-target "$swift_target" \
		-sdk "$helper_sdk_path" \
		-O \
		-module-name GhostexLidSleepHelper \
		-o "$helper_binary" \
		"$LID_SLEEP_HELPER_SOURCE_DIR/Shared/GhostexLidSleepHelperProtocol.swift" \
		"$LID_SLEEP_HELPER_SOURCE_DIR/GhostexLidSleepHelper/main.swift" \
		-Xlinker -sectcreate \
		-Xlinker __TEXT \
		-Xlinker __info_plist \
		-Xlinker "$helper_info_plist"; then
		echo "GPUI lid-sleep helper Swift build failed." >&2
		exit 1
	fi
	chmod 755 "$helper_binary"
	if [[ ! -x "$helper_binary" ]]; then
		echo "GPUI lid-sleep helper build did not produce an executable helper." >&2
		exit 1
	fi
	write_cache_stamp "gpui-lid-sleep-helper-$GHOSTEX_MACOS_ARCH" "$helper_digest"
	printf '%s\n' "$helper_binary"
}

# The Ctrl+G prompt-editor backend is served by the standalone
# GhostexEditor daemon. Ship it inside the app bundle so installed builds resolve
# a real helper; without it the setting silently degrades to the machine editor
# (vi for anyone with no $EDITOR).
stage_gpui_ghostex_editor_app() {
	local editor_executable="$GHOSTEX_EDITOR_APP_DEST/Contents/MacOS/GhostexEditor"
	local editor_digest

	# A release leaves it out: the app downloads it at the first Ctrl+G (packages/first-use/parts.json).
	if node "$REPO_ROOT/tooling/first-use-parts/parts.mjs" left-out prompt-editor "$(first_use_platform)"; then
		rm -rf "$GHOSTEX_EDITOR_APP_DEST"
		return 0
	fi

	# CDXC:Build 2026-09-04 WHY:
	# Every start rebuilt the editor helper (Bun bundle, SwiftPM
	# release build, ad-hoc sign) and re-copied it into the bundle. Skip all of
	# it when its inputs match the last successful staging.
	editor_digest="$(fingerprint_inputs \
		--value "gpui-ghostex-editor-app-v2" \
		--value "arch=$GHOSTEX_MACOS_ARCH" \
		--value "developer=${GHOSTEX_GPUI_SWIFT_DEVELOPER_DIR:-${DEVELOPER_DIR:-}}|$(xcode-select -p 2>/dev/null || true)" \
		--value "swift=$(xcrun swiftc --version 2>/dev/null | head -n 1 || true)" \
		--path "$REPO_ROOT/apps/editor/web" \
		--path "$REPO_ROOT/apps/editor/macos/Package.swift" \
		--path "$REPO_ROOT/apps/editor/macos/Sources" \
		--path "$REPO_ROOT/apps/editor/scripts" \
		--path "$REPO_ROOT/packages/core-ui/chat" \
		--path "$REPO_ROOT/packages/core-ui/app-tooltip.tsx" \
		--path "$REPO_ROOT/packages/components" \
		--path "$REPO_ROOT/packages/shared" \
		--path "$REPO_ROOT/bun.lock" \
		--path "$REPO_ROOT/tsconfig.json")"
	if cache_matches "$(bundle_stamp_key gpui-ghostex-editor-app-$GHOSTEX_MACOS_ARCH)" "$editor_digest" \
		"$GHOSTEX_EDITOR_APP_SOURCE/Contents/MacOS/GhostexEditor" \
		"$editor_executable" \
		"$GHOSTEX_EDITOR_APP_DEST/Contents/Resources/Web/index.html"; then
		echo "Bundled GhostexEditor helper is current; skipping rebuild." >&2
		return 0
	fi

	echo "Building bundled GhostexEditor helper for $GHOSTEX_MACOS_ARCH" >&2
	GHOSTEX_EDITOR_ARCH="$GHOSTEX_MACOS_ARCH" \
		GHOSTEX_EDITOR_SWIFT_DEVELOPER_DIR="${GHOSTEX_GPUI_SWIFT_DEVELOPER_DIR:-${DEVELOPER_DIR:-}}" \
		bash "$GHOSTEX_EDITOR_BUILD_SCRIPT"

	if [[ ! -x "$GHOSTEX_EDITOR_APP_SOURCE/Contents/MacOS/GhostexEditor" ]]; then
		echo "GhostexEditor build did not produce $GHOSTEX_EDITOR_APP_SOURCE/Contents/MacOS/GhostexEditor" >&2
		exit 1
	fi

	rm -rf "$GHOSTEX_EDITOR_APP_DEST"
	/usr/bin/ditto "$GHOSTEX_EDITOR_APP_SOURCE" "$GHOSTEX_EDITOR_APP_DEST"
	if [[ ! -x "$editor_executable" ]]; then
		echo "Packaged GhostexEditor helper is missing or not executable: $editor_executable" >&2
		exit 1
	fi
	if [[ ! -f "$GHOSTEX_EDITOR_APP_DEST/Contents/Resources/Web/index.html" ]]; then
		echo "Packaged GhostexEditor helper is missing its editor web payload." >&2
		exit 1
	fi
	if ! /usr/bin/lipo -archs "$editor_executable" | tr ' ' '\n' | grep -Fxq "$GHOSTEX_MACOS_ARCH"; then
		echo "Packaged GhostexEditor helper does not contain $GHOSTEX_MACOS_ARCH: $editor_executable" >&2
		exit 1
	fi
	write_cache_stamp "$(bundle_stamp_key gpui-ghostex-editor-app-$GHOSTEX_MACOS_ARCH)" "$editor_digest"
}

stage_gpui_lid_sleep_helper() {
	local helper_source helper_dir helper_target

	helper_source="$(build_gpui_lid_sleep_helper)"
	helper_dir="$APP_PATH/Contents/Library/LaunchServices"
	helper_target="$helper_dir/$GPUI_LID_SLEEP_HELPER_LABEL"
	stage_file_if_changed "$helper_source" "$helper_target" 0755
	if [[ ! -x "$helper_target" ]]; then
		echo "Packaged GPUI lid-sleep helper is missing or not executable." >&2
		exit 1
	fi
}

stage_gpui_ghostex_microphone_driver() {
	local driver_executable="$GHOSTEX_MICROPHONE_DRIVER_DEST/Contents/MacOS/GhostexMicrophone"
	local driver_digest

	# The driver keeps its own version in VERSION (independent of the app version) so routine
	# Ghostex updates do not change CFBundleShortVersionString or ask for an admin password again.
	driver_digest="$(fingerprint_inputs \
		--value "gpui-ghostex-microphone-driver-v2" \
		--value "arch=$GHOSTEX_MACOS_ARCH" \
		--value "clang=$(xcrun clang --version 2>/dev/null | head -n 1 || true)" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/VERSION" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/SOURCE_SHA256" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/GhostexMicrophoneDriver.h" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/ring.h" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/ring.c" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/driver.c" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/test_driver.c" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/Info.plist.in" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/LICENSE" \
		--path "$GHOSTEX_MICROPHONE_SOURCE_DIR/build.sh")"
	if cache_matches "$(bundle_stamp_key gpui-ghostex-microphone-driver-$GHOSTEX_MACOS_ARCH)" "$driver_digest" \
		"$driver_executable" \
		"$GHOSTEX_MICROPHONE_DRIVER_DEST/Contents/Info.plist" &&
		[[ -x "$driver_executable" ]]; then
		echo "Bundled GhostexMicrophone.driver is current; skipping rebuild." >&2
		return 0
	fi

	echo "Building bundled GhostexMicrophone.driver for $GHOSTEX_MACOS_ARCH" >&2
	bash "$GHOSTEX_MICROPHONE_SOURCE_DIR/build.sh" \
		--out "$GHOSTEX_MICROPHONE_DRIVER_DEST" \
		--arch "$GHOSTEX_MACOS_ARCH"

	if [[ ! -x "$driver_executable" ]]; then
		echo "Packaged GhostexMicrophone.driver is missing or not executable: $driver_executable" >&2
		exit 1
	fi
	if ! /usr/bin/lipo -archs "$driver_executable" | tr ' ' '\n' | grep -Fxq "$GHOSTEX_MACOS_ARCH"; then
		echo "Packaged GhostexMicrophone.driver does not contain $GHOSTEX_MACOS_ARCH: $driver_executable" >&2
		exit 1
	fi
	write_cache_stamp "$(bundle_stamp_key gpui-ghostex-microphone-driver-$GHOSTEX_MACOS_ARCH)" "$driver_digest"
}

validate_remote_gxserver_linux_package() {
	local package_dir="$1"
	local package_label="$2"
	local required_path file_output

	for required_path in \
		"bin/gxserver" \
		"bin/zmx"; do
		if [[ ! -e "$package_dir/$required_path" ]]; then
			echo "Remote gxserver $package_label package is missing required resource: $required_path" >&2
			return 1
		fi
	done

	if [[ ! -f "$package_dir/bin/ghostex" ]]; then
		echo "Remote gxserver $package_label package is missing the native Ghostex CLI: bin/ghostex" >&2
		return 1
	fi

	for required_path in \
		"bin/gxserver" \
		"bin/zmx"; do
		file_output="$(file "$package_dir/$required_path")"
		if [[ "$file_output" == *"Mach-O"* ]]; then
			echo "Remote gxserver $package_label package contains a macOS binary at $required_path; Linux packages must not ship Mach-O payloads." >&2
			return 1
		fi
		if [[ "$file_output" != *"ELF"* ]]; then
			echo "Remote gxserver $package_label package must contain a native Linux ELF payload at $required_path." >&2
			return 1
		fi
		case "$package_label" in
		LINUX_X64)
			if [[ "$file_output" != *"x86-64"* && "$file_output" != *"x86_64"* ]]; then
				echo "Remote gxserver $package_label package has the wrong Linux ELF architecture at $required_path." >&2
				return 1
			fi
			;;
		LINUX_ARM64)
			if [[ "$file_output" != *"aarch64"* && "$file_output" != *"AArch64"* ]]; then
				echo "Remote gxserver $package_label package has the wrong Linux ELF architecture at $required_path." >&2
				return 1
			fi
			;;
		esac
	done
}

resolve_remote_gxserver_linux_package_source() {
	local configured_source="$1"
	local default_source="$2"
	local staged_source="$3"
	if [[ -n "$configured_source" ]]; then
		printf '%s\n' "$configured_source"
	elif [[ -d "$default_source" ]]; then
		printf '%s\n' "$default_source"
	elif [[ -d "$staged_source" ]]; then
		printf '%s\n' "$staged_source"
	fi
	return 0
}

# The Linux arch this Mac's Docker runs, which is the package a local Cloud Box gets.
local_start_docker_linux_arch() {
	case "$GHOSTEX_MACOS_ARCH" in
	arm64) printf 'arm64\n' ;;
	x86_64) printf 'x64\n' ;;
	esac
}

# CDXC:CloudBoxes 2026-11-02 WHY:
# A local Docker box gets the bundle's Web/gxserver-linux-<arch> copied in, and the published package a local start fell back to predated box mode (no `ghostex box`, no tailcat), so every local box failed at boot. The package for this Mac's Docker arch is built from the checkout (tooling/build-remote-gxserver-linux-release.sh, about 2.5 min cold, 25 s when gxserver is unchanged) when Cloud Box code or the package recipe changed, behind a content-hash stamp. Other gxserver edits do not trigger it, because a cross release build after every server edit would end the 10-second start; a box running a slightly older gxserver is what real providers get too (they install the release package). A failed build (missing musl target, Zig or Go) falls back to the published package with the reason.
# SEE-ALSO: server/package-remote-linux.mjs, server/src/cloud_boxes/local_provider.rs (`package_dir`).
refresh_local_start_box_linux_package() {
	local arch="$1"
	local package_dir="$2"
	local digest
	digest="$(fingerprint_inputs \
		--value "remote-gxserver-linux-box-v1" \
		--value "arch=$arch" \
		--path "$REPO_ROOT/server/src/cloud_boxes" \
		--path "$REPO_ROOT/packages/gx-cloud/src" \
		--path "$REPO_ROOT/packages/gx-protocol/src/cloud_box" \
		--path "$REPO_ROOT/server/package-remote-linux.mjs" \
		--path "$REPO_ROOT/tooling/build-remote-gxserver-linux-release.sh")"
	if cache_matches "remote-gxserver-linux-box-$arch" "$digest" \
		"$package_dir/build-identity.json" "$package_dir/bin/gxserver" "$package_dir/bin/tailcat"; then
		return 0
	fi
	echo "Building the Linux gxserver package ($arch) from this checkout for local Cloud Boxes..." >&2
	if "$REPO_ROOT/tooling/build-remote-gxserver-linux-release.sh" --arch "$arch" --allow-dirty --force >&2; then
		write_cache_stamp "remote-gxserver-linux-box-$arch" "$digest"
		return 0
	fi
	echo "Could not build the Linux gxserver package ($arch); local Cloud Boxes will fail to boot until it builds." >&2
	return 1
}

# CDXC:RemoteMachines 2026-10-01 WHY:
# A local start used to bundle the leftover Linux package under runtime/macos/Web whenever build/ had none, so a Mac shipped a 2026-08-05 gxserver and Linux installs failed. A locally built package is used only while its source revision matches the checkout's gxserver sources; otherwise the published package of this release is used (tooling/release-gpui/dev-remote-gxserver-package.mjs).
# SEE-ALSO: server/package-remote-linux.mjs writes the sourceRevision this compares.
resolve_local_start_remote_gxserver_linux_package() {
	local default_source="$1"
	local package_label="$2"
	local arch revision
	case "$package_label" in
	LINUX_X64) arch="x64" ;;
	LINUX_ARM64) arch="arm64" ;;
	*) return 0 ;;
	esac
	if [[ "$arch" == "$(local_start_docker_linux_arch)" ]] && refresh_local_start_box_linux_package "$arch" "$default_source"; then
		printf '%s\n' "$default_source"
		return 0
	fi
	if [[ -f "$default_source/build-identity.json" ]]; then
		revision="$(sed -n 's/.*"sourceRevision": *"\([0-9a-f]\{40\}\)".*/\1/p' "$default_source/build-identity.json" | head -n 1)"
		if [[ -n "$revision" ]] && git -C "$REPO_ROOT" diff --quiet "$revision" -- \
			server packages/paths packages/find packages/settings-catalog packages/project-docs packages/agent-sync packages/editor-client packages/gx-chat-core packages/gx-protocol .dependencies/zmx 2>/dev/null; then
			printf '%s\n' "$default_source"
			return 0
		fi
	fi
	node "$REPO_ROOT/tooling/release-gpui/dev-remote-gxserver-package.mjs" \
		--arch "$arch" \
		--version "$(resolve_gpui_marketing_version)" \
		--cache-root "$REPO_ROOT/build/remote-gxserver-linux/published" || true
}

stage_remote_gxserver_linux_package_if_available() {
	local configured_source="$1"
	local target_name="$2"
	local package_label="$3"
	local default_source="$4"
	local staged_source="$5"
	local source_dir target_dir validation_output
	local source_is_default=0

	target_dir="$WEB_DIR/$target_name"
	if [[ -z "$configured_source" && "$GHOSTEX_LOCAL_START" == "1" ]]; then
		source_dir="$(resolve_local_start_remote_gxserver_linux_package "$default_source" "$package_label")"
		if [[ -z "$source_dir" ]] || ! validation_output="$(validate_remote_gxserver_linux_package "$source_dir" "$package_label" 2>&1)"; then
			[[ -z "${validation_output:-}" ]] || printf '%s\n' "$validation_output" >&2
			echo "Remote gxserver $package_label package unavailable; this build cannot install gxserver on Linux machines." >&2
			rm -rf "$target_dir"
			return 0
		fi
		mkdir -p "$target_dir"
		rsync -a --delete "$source_dir"/ "$target_dir"/
		return 0
	fi
	source_dir="$(resolve_remote_gxserver_linux_package_source "$configured_source" "$default_source" "$staged_source")"
	if [[ -z "$configured_source" && -d "$default_source" && "$source_dir" == "$default_source" ]]; then
		source_is_default=1
	fi
	if [[ -z "$source_dir" ]]; then
		if [[ "$GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES" == "1" ]]; then
			echo "Missing $package_label remote gxserver package. Set GHOSTEX_REMOTE_GXSERVER_${package_label}_PACKAGE to a prebuilt Linux package directory." >&2
			exit 1
		fi
		return 0
	fi
	if [[ ! -d "$source_dir" ]]; then
		echo "Configured $package_label remote gxserver package is not a directory." >&2
		exit 1
	fi
	if ! validation_output="$(validate_remote_gxserver_linux_package "$source_dir" "$package_label" 2>&1)"; then
		# Auto-discovered packages under build/ are optional for local starts and
		# can become stale when the Linux package contract gains a new resource.
		# Explicit package paths and release builds remain strict.
		if [[ "$source_is_default" == "1" && "$GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES" != "1" ]]; then
			echo "Remote gxserver $package_label default package is stale or incomplete; skipping optional staging." >&2
			rm -rf "$target_dir"
			return 0
		fi
		printf '%s\n' "$validation_output" >&2
		exit 1
	fi
	# CDXC:RemoteMachines 2026-06-24-20:08:
	# GPUI remote gxserver install parity may stage only explicit prebuilt Linux packages into Contents/Resources/Web. Validate required gxserver/zmx/bd/Node/CLI resources and reject Mach-O or wrong-architecture payloads before copying, so runtime install never falls back to source checkout paths or uploads a host macOS package to Linux.
	mkdir -p "$target_dir"
	rsync -a --delete "$source_dir"/ "$target_dir"/
}

stage_remote_gxserver_linux_packages_if_available() {
	stage_remote_gxserver_linux_package_if_available "$GHOSTEX_REMOTE_GXSERVER_LINUX_X64_PACKAGE" "gxserver-linux-x64" "LINUX_X64" "$GHOSTEX_REMOTE_GXSERVER_LINUX_X64_DEFAULT_PACKAGE" "$GHOSTEX_REMOTE_GXSERVER_LINUX_X64_STAGED_PACKAGE"
	stage_remote_gxserver_linux_package_if_available "$GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_PACKAGE" "gxserver-linux-arm64" "LINUX_ARM64" "$GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_DEFAULT_PACKAGE" "$GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_STAGED_PACKAGE"
}

stage_on_demand_remote_gxserver_manifest() {
	local version asset_dir build_manifest component_manifest x64_source arm64_source x64_archive arm64_archive x64_sha arm64_sha
	local -a manifest_args

	version="$(resolve_gpui_marketing_version)"
	asset_dir="${GHOSTEX_ON_DEMAND_ASSET_DIR:-$REPO_ROOT/build/on-demand-assets/$version}"
	build_manifest="$asset_dir/assets.json"
	if [[ ! -f "$build_manifest" ]]; then
		x64_source="$(resolve_remote_gxserver_linux_package_source "$GHOSTEX_REMOTE_GXSERVER_LINUX_X64_PACKAGE" "$GHOSTEX_REMOTE_GXSERVER_LINUX_X64_DEFAULT_PACKAGE" "$GHOSTEX_REMOTE_GXSERVER_LINUX_X64_STAGED_PACKAGE")"
		arm64_source="$(resolve_remote_gxserver_linux_package_source "$GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_PACKAGE" "$GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_DEFAULT_PACKAGE" "$GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_STAGED_PACKAGE")"
		if [[ -z "$x64_source" || -z "$arm64_source" ]]; then
			echo "GHOSTEX_ON_DEMAND_ASSETS=1 requires prebuilt Linux x64 and arm64 remote gxserver packages." >&2
			exit 1
		fi
		validate_remote_gxserver_linux_package "$x64_source" "LINUX_X64" || exit 1
		validate_remote_gxserver_linux_package "$arm64_source" "LINUX_ARM64" || exit 1
		rm -rf "$asset_dir"
		mkdir -p "$asset_dir"
		x64_archive="$asset_dir/gxserver-linux-x64.tar.gz"
		arm64_archive="$asset_dir/gxserver-linux-arm64.tar.gz"
		COPYFILE_DISABLE=1 /usr/bin/tar -czf "$x64_archive" -C "$x64_source" .
		COPYFILE_DISABLE=1 /usr/bin/tar -czf "$arm64_archive" -C "$arm64_source" .
		x64_sha="$(/usr/bin/shasum -a 256 "$x64_archive" | awk '{print $1}')"
		arm64_sha="$(/usr/bin/shasum -a 256 "$arm64_archive" | awk '{print $1}')"
		GHOSTEX_ODA_VERSION="$version" \
			GHOSTEX_ODA_ASSET_DIR="$asset_dir" \
			GHOSTEX_ODA_X64_SHA="$x64_sha" \
			GHOSTEX_ODA_ARM64_SHA="$arm64_sha" \
			node -e '
			const fs = require("fs");
			const path = require("path");
			const env = process.env;
			const entries = [
				{ key: "gxserver-linux-x64", name: "gxserver-linux-x64.tar.gz", sha256: env.GHOSTEX_ODA_X64_SHA },
				{ key: "gxserver-linux-arm64", name: "gxserver-linux-arm64.tar.gz", sha256: env.GHOSTEX_ODA_ARM64_SHA },
			].map((entry) => {
				const filePath = path.join(env.GHOSTEX_ODA_ASSET_DIR, entry.name);
				return { ...entry, bytes: fs.statSync(filePath).size, path: filePath };
			});
			for (const entry of entries) {
				if (!/^[0-9a-f]{64}$/.test(entry.sha256 ?? "")) {
					console.error(`Invalid sha256 for on-demand asset ${entry.name}: ${entry.sha256}`);
					process.exit(1);
				}
			}
			fs.writeFileSync(
				path.join(env.GHOSTEX_ODA_ASSET_DIR, "assets.json"),
				`${JSON.stringify({ assets: entries, version: env.GHOSTEX_ODA_VERSION }, null, 2)}\n`,
			);
		'
	fi
	component_manifest="${GHOSTEX_ON_DEMAND_COMPONENTS_MANIFEST:-$REPO_ROOT/build/on-demand-components/components.json}"
	if [[ -n "${GHOSTEX_ON_DEMAND_COMPONENTS_MANIFEST:-}" && ! -f "$component_manifest" ]]; then
		echo "Configured component manifest does not exist: $component_manifest" >&2
		exit 1
	fi
	# Collab, the sharing extension gxserver downloads when the owner installs it (server/src/collab_shim/install.rs); release builds only.
	"$REPO_ROOT/tooling/collab/seal-component.sh" "darwin-$GHOSTEX_MACOS_ARCH" "$component_manifest"
	# The Storage extension's disk scanner, downloaded when the owner installs Storage (server/src/storage_extension/install.rs); release builds only.
	"$REPO_ROOT/tooling/storage/seal-component.sh" "darwin-$GHOSTEX_MACOS_ARCH" "$component_manifest"
	# The language files gxserver downloads when the Language setting picks one (server/src/languages.rs); release builds only.
	"$REPO_ROOT/tooling/i18n/seal-languages.sh" "$component_manifest"
	# The grammars of the ten heaviest languages, downloaded on first use (apps/desktop/src/app/native_docs/code_grammars.rs); release builds only.
	"$REPO_ROOT/tooling/code-grammars/seal-component.sh" "darwin-$GHOSTEX_MACOS_ARCH" "$component_manifest"
	# The parts that download on first use (packages/first-use/parts.json); release builds only.
	node "$REPO_ROOT/tooling/first-use-parts/parts.mjs" seal "darwin-$GHOSTEX_MACOS_ARCH" "$component_manifest"
	manifest_args=(
		seal
		--build-manifest "$build_manifest"
		--output "$WEB_DIR/on-demand-resources.json"
		--repo "maddada/Ghostex"
	)
	if [[ -f "$component_manifest" ]]; then
		manifest_args+=(--component-manifest "$component_manifest")
	fi
	node "$REPO_ROOT/tooling/release-gpui/on-demand-manifest.mjs" "${manifest_args[@]}"
	node "$REPO_ROOT/tooling/release-gpui/on-demand-manifest.mjs" validate-macos \
		--manifest "$WEB_DIR/on-demand-resources.json"
	rm -rf "$WEB_DIR/gxserver-linux-x64" "$WEB_DIR/gxserver-linux-arm64" "$WEB_DIR/gxserver-linux-amd64" "$WEB_DIR/gxserver-linux-aarch64"
}

# CDXC:Collab 2026-11-09 DECISION:
# User, on a local build's Collab card ("This build of Ghostex has no Collab component."): "can't install this?". A local build seals no on-demand-resources.json, so it carries the Collab component the latest release sealed (tooling/collab/released-components.json: its download tag, size, SHA-256 and Ghostex's signature). gxserver reads it when it has no sealed manifest (server/src/components/mod.rs `sealed`) and installs the released component with the same checks a release build makes. A release build never carries it.
stage_released_collab_component() {
	local pin="$REPO_ROOT/tooling/collab/released-components.json" released local_version
	stage_file_if_changed "$pin" "$WEB_DIR/released-components.json" 0644
	released="$(sed -n 's/^[[:space:]]*"componentVersion":[[:space:]]*"\([^"]*\)".*/\1/p' "$pin" | head -n 1)"
	local_version="$(node "$REPO_ROOT/tooling/collab/component-identity.mjs" 2>/dev/null || true)"
	if [[ -n "$local_version" && "$local_version" != "$released" ]]; then
		echo "Note: Collab's source changed since the released Collab $released; this build installs the released one (Collab $local_version ships with the next release)."
	fi
}

# CDXC:Languages 2026-12-03 WHY: a release carries no language file (the user: "not part of the actual app"; gxserver downloads the one the Language setting picks, server/src/languages.rs). A local build has no sealed manifest to download from, so it carries its own copy of every file in Web/languages/<code>/strings.json, which gxserver reads only when the app has no sealed record for that language. `GHOSTEX_LOCAL_LANGUAGE_FILES=0` leaves it out (to see a local build download).
stage_local_language_files() {
	if [[ "${GHOSTEX_LOCAL_LANGUAGE_FILES:-1}" != "1" ]]; then
		rm -rf "$WEB_DIR/languages"
		return 0
	fi
	local lang_digest
	lang_digest="$(fingerprint_inputs \
		--value "local-language-files-v1" \
		--path "$REPO_ROOT/tooling/i18n/build-language-files.mjs" \
		--path "$REPO_ROOT/packages/i18n/source-strings.json" \
		--path "$REPO_ROOT/packages/i18n/locales")"
	if cache_matches "$(bundle_stamp_key local-language-files)" "$lang_digest" "$WEB_DIR/languages/es/strings.json"; then
		return 0
	fi
	rm -rf "$WEB_DIR/languages"
	node "$REPO_ROOT/tooling/i18n/build-language-files.mjs" --files-only --out "$WEB_DIR/languages" >/dev/null
	rm -f "$WEB_DIR/languages/languages.json"
	write_cache_stamp "$(bundle_stamp_key local-language-files)" "$lang_digest"
}

# CDXC:Highlighting 2026-12-03 WHY: a release downloads the code-grammars component (the ten heaviest
# languages' code colouring) the first time it is needed. A local build has no sealed record to
# download from, so it carries the library in Web/code-grammars, where codesign-gpui-app.sh signs it
# with the app; the desktop reads it only when there is no sealed record
# (apps/desktop/src/app/native_docs/code_grammars.rs). `GHOSTEX_LOCAL_CODE_GRAMMARS=0` leaves it out.
stage_local_code_grammars() {
	if [[ "${GHOSTEX_LOCAL_CODE_GRAMMARS:-1}" != "1" ]]; then
		rm -rf "$WEB_DIR/code-grammars"
		return 0
	fi
	local platform="darwin-arm64"
	[[ "$GHOSTEX_MACOS_ARCH" == "x86_64" ]] && platform="darwin-x64"
	local grammars_version grammars_digest
	grammars_version="$(node "$REPO_ROOT/tooling/code-grammars/component-identity.mjs")"
	grammars_digest="local-code-grammars-v1:$platform:$grammars_version"
	if cache_matches "$(bundle_stamp_key local-code-grammars)" "$grammars_digest" \
		"$WEB_DIR/code-grammars/libghostex_code_grammars.dylib" \
		"$WEB_DIR/code-grammars/code-grammars.json"; then
		return 0
	fi
	rm -rf "$WEB_DIR/code-grammars"
	"$REPO_ROOT/tooling/code-grammars/build-component.sh" --platform "$platform" \
		--stage-only "$WEB_DIR/code-grammars" >/dev/null
	write_cache_stamp "$(bundle_stamp_key local-code-grammars)" "$grammars_digest"
}

# The code-colouring languages the app used to build in: a release downloads them the first time one
# is needed (packages/first-use/parts.json), any other build carries the library in
# Web/code-grammars-common, signed with the app like the one above.
stage_common_code_grammars() {
	local dest="$WEB_DIR/code-grammars-common" platform version stamp
	platform="$(first_use_platform)"
	if [[ "${GHOSTEX_LOCAL_CODE_GRAMMARS:-1}" != "1" ]] ||
		node "$REPO_ROOT/tooling/first-use-parts/parts.mjs" left-out code-grammars-common "$platform"; then
		rm -rf "$dest"
		return 0
	fi
	version="$(node "$REPO_ROOT/tooling/first-use-parts/parts.mjs" version code-grammars-common)"
	stamp="$(bundle_stamp_key common-code-grammars)"
	if cache_matches "$stamp" "$platform:$version" \
		"$dest/libghostex_code_grammars_common.dylib" "$dest/code-grammars.json"; then
		return 0
	fi
	rm -rf "$dest"
	mkdir -p "$dest"
	"$REPO_ROOT/tooling/first-use-parts/recipes/code-grammars-common.sh" "$platform" "$dest" "$version" >&2
	write_cache_stamp "$stamp" "$platform:$version"
}

first_use_platform() {
	if [[ "$GHOSTEX_MACOS_ARCH" == "x86_64" ]]; then echo darwin-x64; else echo darwin-arm64; fi
}

resolve_gpui_marketing_version() {
	if [[ -n "$GHOSTEX_GPUI_MARKETING_VERSION" ]]; then
		printf '%s\n' "$GHOSTEX_GPUI_MARKETING_VERSION"
		return
	fi
	local package_version
	package_version="$(sed -n 's/^[[:space:]]*"version":[[:space:]]*"\([^"]*\)".*/\1/p' "$REPO_ROOT/package.json" | head -n 1)"
	if [[ -z "$package_version" ]]; then
		echo "Could not resolve the GPUI marketing version from package.json; set GHOSTEX_GPUI_MARKETING_VERSION." >&2
		exit 1
	fi
	printf '%s\n' "$package_version"
}

derive_gpui_build_version() {
	local version="${1%%-*}"
	local major minor patch rest
	IFS='.' read -r major minor patch rest <<<"$version"
	if ! [[ "$major" =~ ^[0-9]+$ && "$minor" =~ ^[0-9]+$ && "$patch" =~ ^[0-9]+$ ]]; then
		echo "GPUI version '$1' is not MAJOR.MINOR.PATCH; set GHOSTEX_GPUI_BUILD_VERSION explicitly." >&2
		exit 1
	fi
	printf '%s\n' "$((major * 10000 + minor * 100 + patch))"
}

resolve_gpui_sparkle_framework_source() {
	printf '%s\n' "$GHOSTEX_GPUI_SPARKLE_FRAMEWORK"
}

# Keep only the target CPU slice and Ghostex's supported UI locales in the staged
# Sparkle.framework (never mutate the shared prepare-sparkle.sh cache).
trim_staged_sparkle_framework() {
	local framework_dir="$1"
	local version_dir="$framework_dir/Versions/B"
	local resources_dir="$version_dir/Resources"
	local bin archs tmp_bin mode lproj lproj_name

	if [[ ! -d "$version_dir" ]]; then
		return 0
	fi

	# Thin every universal Mach-O binary in Sparkle.framework to GHOSTEX_MACOS_ARCH.
	# Each slice in a fat Mach-O carries its own LC_CODE_SIGNATURE and entitlements, so
	# codesign-gpui-app.sh's --preserve-metadata=entitlements on Downloader.xpc/Installer.xpc
	# continues to see the target slice's entitlements.
	while IFS= read -r -d '' bin; do
		archs="$(/usr/bin/lipo -archs "$bin" 2>/dev/null || true)"
		if [[ "$archs" == *" "* ]] && tr ' ' '\n' <<<"$archs" | grep -Fxq "$GHOSTEX_MACOS_ARCH"; then
			mode="$(stat -f '%OLp' "$bin")"
			tmp_bin="$bin.thin.$$"
			/usr/bin/lipo -thin "$GHOSTEX_MACOS_ARCH" "$bin" -output "$tmp_bin"
			chmod "$mode" "$tmp_bin"
			mv -f "$tmp_bin" "$bin"
		fi
	done < <(find "$version_dir" -type f -print0)

	# Drop .lproj locale folders outside Ghostex's supported languages (packages/i18n/locales + English).
	if [[ -d "$resources_dir" ]]; then
		for lproj in "$resources_dir"/*.lproj; do
			[[ -d "$lproj" ]] || continue
			lproj_name="$(basename "$lproj")"
			case "$lproj_name" in
			Base.lproj | en.lproj | de.lproj | es.lproj | fr.lproj | id.lproj | ja.lproj | pl.lproj | pt-BR.lproj | pt_BR.lproj | ru.lproj | tr.lproj | zh_CN.lproj | zh-Hans.lproj | zh_Hans.lproj)
				;;
			*)
				rm -rf "$lproj"
				;;
			esac
		done
	fi
}

stage_gpui_sparkle_framework_if_available() {
	local source_dir target_dir
	source_dir="$(resolve_gpui_sparkle_framework_source)"
	if [[ -z "$source_dir" || ! -d "$source_dir" ]]; then
		if [[ "$GHOSTEX_REQUIRE_SPARKLE" == "1" ]]; then
			echo "Missing Sparkle.framework for the GPUI bundle. Set GHOSTEX_GPUI_SPARKLE_FRAMEWORK to a Sparkle.framework directory (release packaging gets it from tooling/release-gpui/prepare-sparkle.sh)." >&2
			exit 1
		fi
		# The staged bundle is reused across builds, so a Sparkle.framework
		# left by an earlier build would keep offering updates to a dev bundle.
		rm -rf "$APP_PATH/Contents/Frameworks/Sparkle.framework"
		return 0
	fi
	if [[ ! -f "$source_dir/Sparkle" && ! -L "$source_dir/Sparkle" ]]; then
		echo "Configured Sparkle framework source does not look like Sparkle.framework: $source_dir" >&2
		exit 1
	fi
	target_dir="$APP_PATH/Contents/Frameworks/$(basename "$source_dir")"
	stage_framework_directory "$source_dir" "$target_dir"
	trim_staged_sparkle_framework "$target_dir"
}

stage_gpui_app_icon() {
	local writer="$SCRIPT_DIR/write-macos-icns.py"

	if [[ ! -d "$APP_ICON_SOURCE_SET" ]]; then
		echo "Missing canonical Ghostex app icon asset set: $APP_ICON_SOURCE_SET" >&2
		exit 1
	fi
	if ! command -v python3 >/dev/null 2>&1; then
		echo "Missing python3; cannot encode the GPUI app icon from $APP_ICON_SOURCE_SET." >&2
		exit 1
	fi
	if [[ ! -f "$writer" ]]; then
		echo "Missing app icon encoder: $writer" >&2
		exit 1
	fi

	local icon_digest
	icon_digest="$(fingerprint_inputs --value "gpui-app-icon-v1" --path "$writer" --path "$APP_ICON_SOURCE_SET")"
	if cache_matches "$(bundle_stamp_key gpui-app-icon)" "$icon_digest" "$APP_ICON_DEST"; then
		return 0
	fi
	mkdir -p "$(dirname "$APP_ICON_DEST")"
	python3 "$writer" "$APP_ICON_SOURCE_SET" "$APP_ICON_DEST"
	if [[ ! -s "$APP_ICON_DEST" ]]; then
		echo "App icon encoder did not write $APP_ICON_DEST" >&2
		exit 1
	fi
	write_cache_stamp "$(bundle_stamp_key gpui-app-icon)" "$icon_digest"
}

sign_gpui_app_bundle() {
	GHOSTEX_GPUI_SIGN_IDENTITY="${GHOSTEX_GPUI_SIGN_IDENTITY:--}" \
		GHOSTEX_GPUI_LID_SLEEP_HELPER_LABEL="$GPUI_LID_SLEEP_HELPER_LABEL" \
		GHOSTEX_GPUI_HELPER_APP_GLOB="$APP_NAME Helper*.app" \
		/bin/bash "$SCRIPT_DIR/codesign-gpui-app.sh" "$APP_PATH"
}

notarize_and_staple_gpui_app_if_requested() {
	if [[ "$GHOSTEX_GPUI_NOTARIZE" != "1" ]]; then
		return 0
	fi
	if [[ -z "$GHOSTEX_GPUI_SIGN_IDENTITY" || "$GHOSTEX_GPUI_SIGN_IDENTITY" == "-" ]]; then
		echo "GHOSTEX_GPUI_NOTARIZE=1 requires GHOSTEX_GPUI_SIGN_IDENTITY (ad-hoc signatures cannot be notarized)." >&2
		exit 1
	fi
	local notarize_zip="$APP_BUILD_DIR/$APP_NAME-notarize.zip"
	rm -f "$notarize_zip"
	/usr/bin/ditto -c -k --keepParent "$APP_PATH" "$notarize_zip"
	xcrun notarytool submit "$notarize_zip" --keychain-profile "$GHOSTEX_NOTARY_PROFILE" --wait
	rm -f "$notarize_zip"
	xcrun stapler staple "$APP_PATH"
	xcrun stapler validate "$APP_PATH"
}

prepare_gpui_app_bundle_path() {
	local stale_app_path
	for stale_app_path in "$APP_PATH".stale.*; do
		if [[ -e "$stale_app_path" ]]; then
			rm -rf "$stale_app_path"
		fi
	done
	# CDXC:Build 2026-09-04 WHY:
	# Local starts stage into the existing bundle instead of wiping it: every
	# staging step is idempotent (rsync --delete, cp, install, or a stamp check),
	# so unchanged payloads such as the CEF framework and code-server become
	# no-ops and only the signatures are redone. This supersedes the 2026-06-26
	# move-then-delete of the whole bundle for local starts; release packaging
	# keeps it below so a DMG never inherits a stale file.
	if [[ "$GHOSTEX_LOCAL_START" == "1" && -d "$APP_PATH" ]]; then
		return
	fi
	if [[ ! -e "$APP_PATH" ]]; then
		return
	fi

	# CDXC:Release 2026-06-26-05:23:
	# Rebuilding GPUI must replace the app bundle even when the previous CEF framework leaves a partially removable directory tree. Move the old bundle off the canonical path first, then best-effort clean the stale bundle so packaging can create a fresh app without launching, restarting, or relying on in-place framework deletion.
	stale_app_path="$APP_PATH.stale.$$"
	rm -rf "$stale_app_path"
	mv "$APP_PATH" "$stale_app_path"
	chmod -R u+w "$stale_app_path" 2>/dev/null || true
	if ! rm -rf "$stale_app_path"; then
		printf 'Warning: could not fully remove stale GPUI app bundle: %s\n' "$stale_app_path" >&2
	fi
}

stage_framework_directory() {
	local source_dir="$1"
	local target_dir="$2"
	local target_parent temp_dir

	if [[ ! -d "$source_dir" ]]; then
		echo "Framework source is not a directory: $source_dir" >&2
		exit 1
	fi

	target_parent="$(dirname "$target_dir")"
	temp_dir="$target_parent/.$(basename "$target_dir").staging.$$"
	rm -rf "$temp_dir"
	mkdir -p "$temp_dir"
	if ! rsync -a "$source_dir"/ "$temp_dir"/; then
		rm -rf "$temp_dir"
		exit 1
	fi
	if ! rm -rf "$target_dir"; then
		rm -rf "$temp_dir"
		exit 1
	fi
	if ! mv "$temp_dir" "$target_dir"; then
		rm -rf "$temp_dir"
		exit 1
	fi
}

stage_cef_framework_if_changed() {
	local target_dir framework_digest
	target_dir="$APP_PATH/Contents/Frameworks/$(basename "$CEF_FRAMEWORK")"

	# CDXC:Build 2026-09-04 WHY:
	# The 300MB framework was copied into the bundle on every start. Copy it only
	# when the cached CEF distribution changes; the signed copy in the bundle
	# intentionally differs from the cache, so compare the cache identity, not
	# the staged files.
	framework_digest="$(fingerprint_inputs \
		--value "cef-framework-stage-v1" \
		--value "arch=$GHOSTEX_MACOS_ARCH" \
		--value "libcef=$(path_identity "$CEF_FRAMEWORK/Chromium Embedded Framework")" \
		--path "$CEF_DISTRIBUTION_DIR/archive.json" \
		--path "$CEF_FRAMEWORK/Resources/Info.plist")"
	if cache_matches "$(bundle_stamp_key cef-framework-staged)" "$framework_digest" \
		"$target_dir/Chromium Embedded Framework" \
		"$target_dir/Resources/Info.plist"; then
		echo "CEF framework is current in the staged bundle; skipping copy."
		return 0
	fi
	stage_framework_directory "$CEF_FRAMEWORK" "$target_dir"
	write_cache_stamp "$(bundle_stamp_key cef-framework-staged)" "$framework_digest"
}

stage_code_server_payload_if_changed() {
	local target_dir="$WEB_DIR/code-server"
	local payload_digest

	# CDXC:Build 2026-09-04 WHY:
	# The 460MB, 5.5k-file code-server payload was re-copied on every start.
	# prepare-macos-runtime.sh already stamps the runtime package, so reuse that
	# stamp plus the identity of the files the app launches as the payload
	# identity and skip the copy when it matches the staged bundle.
	payload_digest="$(fingerprint_inputs \
		--value "code-server-stage-v1" \
		--value "arch=$GHOSTEX_MACOS_ARCH" \
		--value "entry=$(path_identity "$WEB_SOURCE_DIR/code-server/out/node/entry.js")" \
		--value "node=$(path_identity "$WEB_SOURCE_DIR/code-server/lib/node")" \
		--value "vscode=$(path_identity "$WEB_SOURCE_DIR/code-server/lib/vscode/out/server-main.js")" \
		--path "$(cache_stamp_path "code-server-package-$GHOSTEX_MACOS_ARCH")")"
	if cache_matches "$(bundle_stamp_key code-server-staged)" "$payload_digest" \
		"$target_dir/out/node/entry.js" \
		"$target_dir/lib/node" \
		"$target_dir/lib/vscode/out/server-main.js"; then
		echo "code-server payload is current in the staged bundle; skipping copy."
		return 0
	fi
	rsync -a --delete "$WEB_SOURCE_DIR/code-server/" "$target_dir/"
	chmod 755 "$target_dir/lib/node"
	write_cache_stamp "$(bundle_stamp_key code-server-staged)" "$payload_digest"
}

# CDXC:Build 2026-09-23 WHY:
# Signing rewrites the staged copies of these binaries, so they never match their sources again: rsync or cp copied an unsigned original back on every start and every nested signature was redone.
# Record which source identity each staged copy came from and copy only when that changes, so codesign-gpui-app.sh can reuse the existing signature.
staged_copy_stamp_key() {
	printf 'staged-copy-%s\n' "$(md5 -q -s "$1")"
}

stage_file_if_changed() {
	local source_path="$1" target_path="$2" mode="$3" key digest
	key="$(staged_copy_stamp_key "$target_path")"
	digest="$mode:$(path_identity "$source_path")"
	if cache_matches "$key" "$digest" "$target_path"; then
		return 0
	fi
	mkdir -p "$(dirname "$target_path")"
	install -m "$mode" "$source_path" "$target_path"
	write_cache_stamp "$key" "$digest"
}

stage_tree_if_changed() {
	local source_dir="$1" target_dir="$2" key digest
	key="$(staged_copy_stamp_key "$target_dir")"
	digest="$(cd "$source_dir" && find . \( -type f -o -type l \) -print0 | LC_ALL=C sort -z | xargs -0 stat -f '%N:%m:%z:%p' | md5 -q)"
	if cache_matches "$key" "$digest" "$target_dir"; then
		return 0
	fi
	mkdir -p "$target_dir"
	rsync -a --delete "$source_dir/" "$target_dir/"
	write_cache_stamp "$key" "$digest"
}

stage_local_start_code_server() {
	local source_dir="$WEB_SOURCE_DIR/code-server"
	local store_root="$REPO_ROOT/build/dev-components.noindex/code-server"
	local pointer_path="$WEB_DIR/local-start-code-server-root"
	local payload_digest runtime_dir staging_dir entry previous_kept=0

	# CDXC:CodeEditor 2026-09-23 DECISION:
	# User chose to keep code-server out of `cargo xtask start` bundles. Each code-server build is cloned once (APFS copy-on-write, near free) into a content-named folder under build/dev-components.noindex/, and the bundle records that folder in Web/local-start-code-server-root.
	# A rebuild gets a new folder, so a running app keeps its own copy until it restarts. Only lib/node stays in the bundle, where the signed runtime paths expect it.
	# SEE-ALSO: source_code_server_repo_root_candidates in apps/desktop/src/app/helpers/source_server/code_server.rs, code_server_store_root in tooling/xtask/src/start/mod.rs.
	if [[ ! -f "$source_dir/out/node/entry.js" ]]; then
		rm -f "$pointer_path"
		return 0
	fi
	payload_digest="$(fingerprint_inputs \
		--value "local-start-code-server-v1" \
		--value "arch=$GHOSTEX_MACOS_ARCH" \
		--value "entry=$(path_identity "$source_dir/out/node/entry.js")" \
		--value "node=$(path_identity "$source_dir/lib/node")" \
		--value "vscode=$(path_identity "$source_dir/lib/vscode/out/server-main.js")" \
		--path "$(cache_stamp_path "code-server-package-$GHOSTEX_MACOS_ARCH")")"
	runtime_dir="$store_root/$GHOSTEX_MACOS_ARCH-${payload_digest:0:16}"
	if [[ ! -f "$runtime_dir/out/node/entry.js" ]]; then
		mkdir -p "$store_root"
		staging_dir="$store_root/.staging.$$"
		rm -rf "$staging_dir" "$runtime_dir"
		cp -c -R "$source_dir" "$staging_dir"
		mv "$staging_dir" "$runtime_dir"
	fi
	# Keep this build and the newest other one, which a still-running app may be using.
	while IFS= read -r entry; do
		entry="${entry%/}"
		[[ "$entry" == "$runtime_dir" ]] && continue
		if [[ "$previous_kept" == "0" ]]; then
			previous_kept=1
			continue
		fi
		rm -rf "$entry"
	done < <(ls -1dt "$store_root"/*/ 2>/dev/null)

	if [[ -d "$WEB_DIR/code-server" && -n "$(find "$WEB_DIR/code-server" -mindepth 1 -maxdepth 1 ! -name lib -print -quit)" ]]; then
		rm -rf "$WEB_DIR/code-server"
	fi
	if [[ -d "$WEB_DIR/code-server/lib" && -n "$(find "$WEB_DIR/code-server/lib" -mindepth 1 -maxdepth 1 ! -name node -print -quit)" ]]; then
		rm -rf "$WEB_DIR/code-server/lib"
	fi
	stage_file_if_changed "$source_dir/lib/node" "$WEB_DIR/code-server/lib/node" 0755
	if [[ ! -f "$pointer_path" || "$(<"$pointer_path")" != "$runtime_dir" ]]; then
		printf '%s\n' "$runtime_dir" >"$pointer_path"
	fi
	echo "code-server runs from $runtime_dir (kept outside the local-start bundle)."
}

cef_component_version() {
	local cef_distribution_root version_header raw_version
	cef_distribution_root="$(dirname "$CEF_FRAMEWORK")"
	version_header="$cef_distribution_root/include/cef_version.h"
	raw_version="$(sed -n 's/^#define CEF_VERSION "\([^"]*\)"$/\1/p' "$version_header" | head -n 1)"
	if [[ -z "$raw_version" ]]; then
		echo "Could not resolve the cef-rs CEF version from $version_header" >&2
		exit 1
	fi
	printf '%s\n' "$raw_version" | sed 's/[^A-Za-z0-9._-]/-/g'
}

prepare_cef_component_asset() {
	local component_version component_tag asset_dir asset_path component_manifest stage_root staged_framework
	local published_asset_names signing_identity expected_team actual_team components_repo
	component_version="$(cef_component_version)"
	# Component tags live in the components repository (GHOSTEX_COMPONENTS_REPO, resolved by components-repo.mjs).
	components_repo="$(node "$REPO_ROOT/tooling/release-gpui/components-repo.mjs")"
	component_tag="cef-$component_version"
	asset_dir="${GHOSTEX_ON_DEMAND_COMPONENT_ASSET_DIR:-$REPO_ROOT/build/on-demand-components/assets}"
	component_manifest="${GHOSTEX_ON_DEMAND_COMPONENTS_MANIFEST:-$REPO_ROOT/build/on-demand-components/components.json}"
	asset_path="$asset_dir/cef-$component_version-darwin-$GHOSTEX_MACOS_ARCH.tar.gz"
	stage_root="$(mktemp -d "$GPUI_DIR/build/cef-component-stage-XXXXXX")"
	staged_framework="$stage_root/Chromium Embedded Framework.framework"
	mkdir -p "$asset_dir"
	published_asset_names=""
	if command -v gh >/dev/null 2>&1; then
		published_asset_names="$(gh release view "$component_tag" --repo "$components_repo" --json assets --jq '.assets[].name' 2>/dev/null || true)"
	fi
	if printf '%s\n' "$published_asset_names" | grep -Fxq "$(basename "$asset_path")"; then
		gh release download "$component_tag" \
			--repo "$components_repo" \
			--pattern "$(basename "$asset_path")" \
			--dir "$asset_dir" \
			--clobber
		/usr/bin/tar -xzf "$asset_path" -C "$stage_root"
		codesign --verify --deep --strict --verbose=2 "$staged_framework"
		echo "Reused published signed CEF component $component_tag."
	else
		stage_framework_directory "$CEF_FRAMEWORK" "$staged_framework"
		GHOSTEX_GPUI_SIGN_IDENTITY="${GHOSTEX_GPUI_SIGN_IDENTITY:--}" \
			GHOSTEX_GPUI_SIGN_TIMESTAMP_FLAG="${GHOSTEX_GPUI_SIGN_TIMESTAMP_FLAG:---timestamp}" \
			"$SCRIPT_DIR/codesign-gpui-app.sh" --cef-framework "$staged_framework"
		"$REPO_ROOT/tooling/release-gpui/create-deterministic-tar.sh" "$stage_root" "$asset_path"
	fi
	signing_identity="${GHOSTEX_GPUI_SIGN_IDENTITY:--}"
	if [[ "$signing_identity" != "-" ]]; then
		expected_team="$(printf '%s\n' "$signing_identity" | sed -n 's/.*(\([A-Z0-9][A-Z0-9]*\))$/\1/p')"
		actual_team="$(codesign -dv --verbose=4 "$staged_framework" 2>&1 | sed -n 's/^TeamIdentifier=//p')"
		if [[ -z "$expected_team" || "$actual_team" != "$expected_team" ]]; then
			echo "Signed CEF component team mismatch: expected ${expected_team:-unknown}, found ${actual_team:-none}." >&2
			exit 1
		fi
	fi
	rm -rf "$stage_root"
	node "$REPO_ROOT/tooling/release-gpui/publish-component.mjs" \
		--metadata-only \
		--component cef \
		--version "$component_version" \
		--asset-dir "$asset_dir" \
		--output "$component_manifest"
	echo "Prepared signed CEF component $component_version: $asset_path"
}

while [[ $# -gt 0 ]]; do
	case "$1" in
	--run)
		RUN_APP=1
		shift
		;;
	*)
		echo "Unknown argument: $1" >&2
		exit 1
		;;
	esac
done

default_macos_arch() {
	if [[ "$(/usr/sbin/sysctl -in hw.optional.arm64 2>/dev/null || true)" == "1" ]]; then
		printf 'arm64\n'
		return
	fi
	uname -m
}

GHOSTEX_MACOS_ARCH="${GHOSTEX_MACOS_ARCH:-$(default_macos_arch)}"
case "$GHOSTEX_MACOS_ARCH" in
arm64 | aarch64)
	GHOSTEX_MACOS_ARCH="arm64"
	RUST_TARGET_ARCH="aarch64"
	;;
x86_64 | x64 | amd64)
	GHOSTEX_MACOS_ARCH="x86_64"
	RUST_TARGET_ARCH="x86_64"
	;;
*)
	echo "Unsupported GHOSTEX_MACOS_ARCH: $GHOSTEX_MACOS_ARCH" >&2
	exit 1
	;;
esac

CEF_CACHE_DIR="$GPUI_DIR/build/cef-cache"
export CEF_PATH="$CEF_CACHE_DIR"
# shellcheck source=cef-distribution.sh
source "$SCRIPT_DIR/cef-distribution.sh"
ghostex_prepare_versioned_cef_path "$CEF_CACHE_DIR" >/dev/null
CEF_DISTRIBUTION_DIR="$(ghostex_cef_distribution_dir "$CEF_CACHE_DIR" "$RUST_TARGET_ARCH-apple-darwin")"
BUILD_CACHE_DIR="${GHOSTEX_BUILD_CACHE_DIR:-$REPO_ROOT/build/$GHOSTEX_MACOS_ARCH/build-cache}"
# shellcheck source=build-cache.sh
source "$SCRIPT_DIR/build-cache.sh"
# shellcheck source=session-host-app.sh
source "$SCRIPT_DIR/session-host-app.sh"
# Stamp fingerprints run on the Node runtime that prepare-macos-runtime.sh
# staged, the same one it used for its own stamps; on-demand release bundles
# ship no Node runtime and use the packager host's node like the release tooling.
if [[ -z "${GXSERVER_NODE_BIN:-}" && -x "$WEB_SOURCE_DIR/code-server/lib/node" ]]; then
	GXSERVER_NODE_BIN="$WEB_SOURCE_DIR/code-server/lib/node"
fi

GPUI_MARKETING_VERSION="$(resolve_gpui_marketing_version)"
GPUI_BUILD_VERSION="${GHOSTEX_GPUI_BUILD_VERSION:-$(derive_gpui_build_version "$GPUI_MARKETING_VERSION")}"

validate_completion_sound_assets
validate_cli_resources
validate_source_runtime_resources
validate_local_gxserver_runtime_resources
validate_build_toolchain_dependencies
validate_ghosttykit_archive

if [[ "${GHOSTEX_GPUI_USE_PREBUILT_SIDEBAR:-0}" != "1" || ! -d "$GPUI_DIR/dist/sidebar" ]]; then
	/bin/bash "$SCRIPT_DIR/build-macos-sidebar.sh"
fi

if [[ "$GHOSTEX_GPUI_USE_PREBUILT_RUST" == "1" ]]; then
	for binary_path in \
		"$GPUI_DIR/target/release/ghostex-gpui" \
		"$GPUI_DIR/target/release/ghostex-gpui-cef-helper"; do
		if [[ ! -x "$binary_path" ]]; then
			echo "Prebuilt GPUI Rust artifact is missing executable: $binary_path" >&2
			exit 1
		fi
		if ! /usr/bin/lipo -archs "$binary_path" | tr ' ' '\n' | grep -Fxq "$GHOSTEX_MACOS_ARCH"; then
			echo "Prebuilt GPUI Rust artifact does not contain $GHOSTEX_MACOS_ARCH: $binary_path" >&2
			exit 1
		fi
	done
	echo "Using prebuilt GPUI Rust binaries and CEF payload."
else
	/bin/bash "$SCRIPT_DIR/build-macos-rust.sh"
fi

CEF_FRAMEWORK="$CEF_DISTRIBUTION_DIR/Chromium Embedded Framework.framework"
if [[ ! -d "$CEF_FRAMEWORK" ]]; then
	echo "cef-rs did not produce a Chromium Embedded Framework under $CEF_DISTRIBUTION_DIR" >&2
	exit 1
fi

if [[ "$GHOSTEX_ON_DEMAND_ASSETS" == "1" ]]; then
	prepare_cef_component_asset
fi

prepare_gpui_app_bundle_path
mkdir -p "$APP_PATH/Contents/MacOS" "$APP_PATH/Contents/Resources" "$APP_PATH/Contents/Frameworks"
stage_file_if_changed "$GPUI_DIR/target/release/ghostex-gpui" "$APP_PATH/Contents/MacOS/$APP_NAME" 0755
stage_gpui_app_icon
# The licence notices of the bundled third-party parts (the theme preset palettes among them).
stage_file_if_changed "$REPO_ROOT/THIRD_PARTY_NOTICES.md" "$APP_PATH/Contents/Resources/THIRD_PARTY_NOTICES.md" 0644
if [[ "$GHOSTEX_ON_DEMAND_ASSETS" != "1" ]]; then
	stage_cef_framework_if_changed
else
	rm -rf "$APP_PATH/Contents/Frameworks/$(basename "$CEF_FRAMEWORK")"
fi
rsync -a --delete --exclude=/sounds/ "$GPUI_DIR/dist/sidebar/" "$APP_PATH/Contents/Resources/sidebar/"
# The composited terminal engine uses Ghostty's real zsh integration for OSC
# 133 prompt semantics. Keep the upstream loader beside the packaged binary so
# an idle shell is recognized as safe to close instead of being mistaken for a
# running foreground command.
# `install -C` leaves an identical file untouched, so unchanged resources keep
# their modification time and the /Applications sync skips them.
find "$APP_PATH/Contents/Resources/shell-integration" -mindepth 1 -maxdepth 1 ! -name zsh -exec rm -rf {} + 2>/dev/null || true
mkdir -p "$APP_PATH/Contents/Resources/shell-integration/zsh"
install -C -m 0644 "$REPO_ROOT/.dependencies/ghostty/src/shell-integration/zsh/.zshenv" \
	"$APP_PATH/Contents/Resources/shell-integration/zsh/.zshenv"
install -C -m 0644 "$REPO_ROOT/.dependencies/ghostty/src/shell-integration/zsh/ghostty-integration" \
	"$APP_PATH/Contents/Resources/shell-integration/zsh/ghostty-integration"
mkdir -p "$SOUND_DEST_DIR"
for staged_sound in "$SOUND_DEST_DIR"/*; do
	[[ -e "$staged_sound" ]] || continue
	if ! printf '%s\n' "${completion_sound_assets[@]}" | grep -Fxq "$(basename "$staged_sound")"; then
		rm -rf "$staged_sound"
	fi
done
for asset in "${completion_sound_assets[@]}"; do
	install -C -m 0644 "$SOUND_SRC_DIR/$asset" "$SOUND_DEST_DIR/$asset"
done

# CDXC:Cli 2026-06-24-12:56:
# GPUI Settings CLI repair may only link public wrappers to app-owned bundled resources. Stage the public ghostex/gx commands and bundled Ghostex skills under Contents/Resources/CLI so packaged repairs and fixed `ghostex ... install-skill` actions do not depend on a source checkout.
# CDXC:AgentSkills 2026-06-26-13:47: The GPUI app bundle must carry `$ghostex-move-codex-session` with the other CLI skills so `ghostex move-codex-session install-skill` works from installed builds.
# CDXC:Cli 2026-07-13: `ghostex` is the native Rust CLI from the
# app-owned gxserver package; `gx` is a bundle-internal symlink to it.
# Since 2026-10-23 `ghostex` is a link to that package's gxserver, which runs as the CLI under this name (CDXC:Release in server/src/main.rs).
# CDXC:Build 2026-11-08 FIX: PR #481 removed the `mkdir -p "$CLI_DIR/skills"` that used to create
# CLI/ before these links, so a freshly staged bundle had no CLI/ and every build after it failed at
# the ghostex link ("No such file or directory"). Create the folder explicitly.
ensure_symlink() {
	local target="$1" link_path="$2"
	if [[ -L "$link_path" && "$(readlink "$link_path")" == "$target" ]]; then
		return 0
	fi
	[[ -L "$link_path" ]] || rm -rf "$link_path"
	ln -sfh "$target" "$link_path"
}
mkdir -p "$CLI_DIR"
find "$CLI_DIR" -mindepth 1 -maxdepth 1 ! -name ghostex ! -name gx ! -name skills -exec rm -rf {} + 2>/dev/null || true
ensure_symlink "../Web/gxserver/bin/gxserver" "$CLI_DIR/ghostex"
ensure_symlink "ghostex" "$CLI_DIR/gx"
# Bundles staged before 2026-11-06 carry CLI/skills as a real folder; it is now a link to the
# gxserver package's skills (staged below with the package).
ensure_symlink "../Web/gxserver/skills" "$CLI_DIR/skills"

# CDXC:CodeEditor 2026-06-24-23:17:
# Stage the full native-reviewed Web/code-server runtime beside the GPUI app resources so Source opens from the packaged app exactly like macOS.
# CDXC:Build 2026-07-08-04:55:
# GPUI local starts seal the freshly built app-owned gxserver package and shared
# Web/bin tools into Contents/Resources/Web, matching the native start command's
# daemon ownership instead of launching against the main Ghostex.app bundle.
# Bundles staged before Portless was removed (2026-10-21) still carry Web/portless.
rm -rf "$WEB_DIR/portless"
stage_tree_if_changed "$WEB_BIN_SOURCE_DIR" "$WEB_DIR/bin"
stage_tree_if_changed "$GXSERVER_SOURCE_DIR" "$WEB_DIR/gxserver"
# CDXC:AgentSkills 2026-11-06 WHY: a Mac that runs gxserver without the Ghostex app (a remote Mac mini, installed by Settings > Devices or from the DMG's Web/gxserver) got only this package, and the skills lived in CLI/skills outside it, so every skill install there failed with "Could not find ghostex-cli". The skills now live in the package itself, as the Linux package has carried them since 2026-09-11 (server/package-remote-linux.mjs), and CLI/skills is a link to them so the app ships one copy.
# SEE-ALSO: gxserver_package_skills_dir in server/src/ghostex_cli/skills.rs.
PACKAGE_SKILLS_DIR="$WEB_DIR/gxserver/skills"
mkdir -p "$PACKAGE_SKILLS_DIR"
for staged_skill in "$PACKAGE_SKILLS_DIR"/*; do
	[[ -e "$staged_skill" ]] || continue
	if ! printf '%s\n' "${bundled_cli_skill_assets[@]}" | grep -Fxq "$(basename "$staged_skill")"; then
		rm -rf "$staged_skill"
	fi
done
for skill_name in "${bundled_cli_skill_assets[@]}"; do
	mkdir -p "$PACKAGE_SKILLS_DIR/$skill_name"
	rsync -a --delete "$REPO_ROOT/skills/$skill_name/" "$PACKAGE_SKILLS_DIR/$skill_name/"
done
# CDXC:Release 2026-10-23 WHY: the gxserver package's `zmx` is the same build as Web/bin/zmx (only its signature timestamp differed), so it is a relative link into the bundle, and since gxserver and the CLI became one program (CDXC:Release 2026-10-23 in server/src/main.rs) `ghostex` and CLI/ghostex are links to gxserver. gxserver stays the real file so the daemon keeps its code identity; the CLI maps its realpath back to CLI/ghostex to find CLI/skills. The remote Mac install archives this package with `tar -h` so the links arrive as files. Supersedes the 2026-10-20 note, when CLI/ghostex was a separate real binary.
# SEE-ALSO: gpui_upload_install_bundled_remote_gxserver_and_read_token_inner in apps/desktop/src/app/helpers/remote/install.rs, current_cli_executable in server/src/ghostex_cli/launchers.rs.
# CDXC:RemotePairing 2026-11-04 WHY: the package's programs now live in GhostexServer.app and GhostexSessions.app with bin/ links to them (package-macos-gxserver-bundles.sh), and every link stays inside the package so the remote Mac install can upload it without `tar -h`. Web/bin/zmx, the app's own copy, became a link to the package's zmx so the app still ships one zmx. Supersedes the zmx half of the 2026-10-23 note above.
# Signed builds stage the sole GhostexSessions.app inside GhostexSessionHost.app and point both
# bin/zmx links into it inside stage_session_host_app below (ad-hoc builds keep it in Web/gxserver).
for linked_tool in gxserver ghostex; do
	if [[ ! -x "$WEB_DIR/gxserver/bin/$linked_tool" ]]; then
		echo "The gxserver package's bin/$linked_tool link does not resolve inside the bundle." >&2
		exit 1
	fi
done
if [[ "$GHOSTEX_ON_DEMAND_ASSETS" == "1" ]]; then
	rm -rf "$WEB_DIR/code-server"
	rm -f "$WEB_DIR/local-start-code-server-root"
elif [[ "$GHOSTEX_LOCAL_START" == "1" ]]; then
	stage_local_start_code_server
else
	rm -f "$WEB_DIR/local-start-code-server-root"
	stage_code_server_payload_if_changed
fi
if [[ "$GHOSTEX_ON_DEMAND_ASSETS" == "1" ]]; then
	stage_on_demand_remote_gxserver_manifest
	rm -f "$WEB_DIR/released-components.json" "$WEB_DIR/released-linux-code-server.json"
	rm -rf "$WEB_DIR/languages" "$WEB_DIR/code-grammars"
else
	rm -f "$WEB_DIR/on-demand-resources.json"
	stage_remote_gxserver_linux_packages_if_available
	stage_released_collab_component
	# Signed Linux editor records from the 13.10.0 Linux release bundles.
	stage_file_if_changed "$REPO_ROOT/tooling/release-gpui/released-linux-code-server.json" "$WEB_DIR/released-linux-code-server.json" 0644
	stage_local_language_files
	stage_local_code_grammars
fi
stage_common_code_grammars

# CDXC:Onboarding 2026-11-11 DECISION: User, on the first-run page (step 4), picked "On by default, never ask": SUEnableAutomaticChecks makes Sparkle check for updates on its own from the first launch, so it never asks "Check for updates automatically?" on the second one (tooling/release-gpui/macos.sh checks the key is there).
# Write to a temp plist and install only when content differs so unchanged plists keep their
# mtime and don't invalidate outer bundle signatures or force /Applications rsync copies.
APP_INFO_PLIST_TMP="$(mktemp -t ghostex-gpui-info-plist.XXXXXX)"
cat >"$APP_INFO_PLIST_TMP" <<EOF_PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleExecutable</key>
	<string>$APP_NAME</string>
	<key>CFBundleIdentifier</key>
	<string>$GPUI_BUNDLE_ID</string>
	<key>CFBundleIconFile</key>
	<string>AppIcon</string>
	<!-- CDXC:OsIntegration 2026-06-24-13:15:
	GPUI packaging must mirror the Swift app Launch Services declarations so Settings can report the packaged app as an available editor, script handler, and ghostex:// target.
	Use LSHandlerRank Alternate here because app installation should only register GPUI as a candidate handler; explicit Settings actions own default-setting mutations.
	Helper app plists intentionally omit these declarations because only the main app bundle should register document and URL handling.
	-->
	<key>CFBundleDocumentTypes</key>
	<array>
		<dict>
			<key>CFBundleTypeExtensions</key>
			<array>
				<string>*</string>
			</array>
			<key>CFBundleTypeName</key>
			<string>Editable Files</string>
			<key>CFBundleTypeRole</key>
			<string>Editor</string>
			<key>LSHandlerRank</key>
			<string>Alternate</string>
			<key>LSItemContentTypes</key>
			<array>
				<string>public.text</string>
				<string>public.source-code</string>
				<string>public.script</string>
				<string>public.data</string>
			</array>
		</dict>
		<dict>
			<key>CFBundleTypeExtensions</key>
			<array>
				<string>command</string>
				<string>tool</string>
				<string>sh</string>
			</array>
			<key>CFBundleTypeName</key>
			<string>Script Files</string>
			<key>CFBundleTypeRole</key>
			<string>Shell</string>
			<key>LSHandlerRank</key>
			<string>Alternate</string>
			<key>LSItemContentTypes</key>
			<array>
				<string>public.shell-script</string>
				<string>public.unix-executable</string>
			</array>
		</dict>
	</array>
	<key>CFBundleURLTypes</key>
	<array>
		<dict>
			<key>CFBundleURLName</key>
			<string>Ghostex URL</string>
			<key>CFBundleURLSchemes</key>
			<array>
				<string>ghostex</string>
			</array>
		</dict>
	</array>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>$APP_NAME</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$GPUI_MARKETING_VERSION</string>
	<key>CFBundleVersion</key>
	<string>$GPUI_BUILD_VERSION</string>
	<!-- The GHOSTEXHomeDirectoryName/.ghostex-gpui keys were removed as
	vestigial and misleading: only the macOS Swift host's GhostexAppStorage
	reads them and none of it ships in this bundle. GPUI Rust resolves
	GHOSTEX_HOME or the same XDG storage directories used on Linux. -->
	<key>LSMinimumSystemVersion</key>
	<string>15.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<!-- Chromium's passkey/security-key flow can request Bluetooth transport.
	macOS terminates apps that reach that privacy boundary without a usage
	description, so keep this declaration in parity with the Swift host. -->
	<key>NSBluetoothAlwaysUsageDescription</key>
	<string>Ghostex uses Bluetooth only when a website in a Chromium browser pane requests browser features such as passkeys, security keys, or Bluetooth devices.</string>
	<!-- Browser panes prompt in-app before a page may capture the microphone
	or camera, and macOS then applies its own consent on top. Both usage
	descriptions must exist or macOS terminates the app at that boundary
	instead of showing its prompt. -->
	<key>NSMicrophoneUsageDescription</key>
	<string>Ghostex uses the microphone when you dictate a message in the chat, and when you allow a website in a browser pane to use it, for features such as voice input or calls.</string>
	<key>NSSpeechRecognitionUsageDescription</key>
	<string>Ghostex turns what you dictate in the chat into text.</string>
	<key>NSCameraUsageDescription</key>
	<string>Ghostex uses the camera only when you allow a website in a Chromium browser pane to use it, for features such as video calls.</string>
	<key>SUEnableAutomaticChecks</key>
	<true/>
	<key>SUEnableDownloaderService</key>
	<true/>
	<key>SUEnableInstallerLauncherService</key>
	<true/>
	<key>SUFeedURL</key>
	<string>$GHOSTEX_GPUI_SPARKLE_FEED_URL</string>
	<key>SUPublicEDKey</key>
	<string>$GHOSTEX_GPUI_SPARKLE_PUBLIC_ED_KEY</string>
</dict>
</plist>
EOF_PLIST

if [[ "${GHOSTEX_GPUI_ISOLATED_START:-0}" == "1" ]]; then
	# Persist the profile for Finder/Dock launches, without changing launchctl's global environment.
	# The temporary plist, like every other edit here: the staged one is replaced by it below, and a first build has none yet.
	python3 - "$APP_INFO_PLIST_TMP" <<'PY_ISOLATED_PLIST'
import os
import plistlib
import sys

plist_path = sys.argv[1]
with open(plist_path, "rb") as file:
    info = plistlib.load(file)
info["LSEnvironment"] = {key: os.environ[key] for key in (
    "GHOSTEX_HOME", "GHOSTEX_GXSERVER_DEV_PORT", "GHOSTEX_GPUI_CEF_REMOTE_DEBUGGING_PORT", "GHOSTEX_CODE_SERVER_PORT", "CODE_SERVER_CONFIG",
    "GHOSTEX_GXSERVER_CLI", "GHOSTEX_GXSERVER_BIN", "GHOSTEX_TELEMETRY_DISABLED", "GHOSTEX_OWNER_KEYS_STORE",
) if key in os.environ}
with open(plist_path, "wb") as file:
    plistlib.dump(info, file)
PY_ISOLATED_PLIST
fi

# CDXC:OsIntegration 2026-11-30 WHY: every test copy of the app (a worktree build, `cargo xtask build`,
# an isolated start in ~/Applications, a release smoke copy such as Ghostex-Smoke.app, a copy a thread
# made by hand) carried the installed app's document and URL claims, and LaunchServices registers a bundle
# whenever it is launched, opened in Finder or sits in an Applications folder. Unregistering after the build
# (the end of this script) did not hold, because launching the copy registered it again: on 2026-11-30 the
# user's Open With menu for a .txt file listed Ghostex-3, Ghostex-Jay-Preview, Ghostex-Smoke (12.2.0 and
# 12.1.1), Ghostex-T772, Ghostex-UI-Revamp and an old Ghostex 11.2.2 next to the real Ghostex ("we
# shouldn't add multiple ghostex there!"), and LaunchServices held 852 Ghostex entries. So a bundle claims
# documents and ghostex:// only when its builder says it is the app people install:
# GHOSTEX_GPUI_OPEN_WITH_CLAIMS=1 comes from the release (tooling/release-gpui/macos.sh phase_assemble,
# which checks the keys are there) and from a plain, not isolated `cargo xtask start` (and so
# `cargo xtask rebuild`), whose bundle becomes /Applications/Ghostex.app. Every other build leaves both
# keys out. Opt-in rather than opt-out because the hand-made copies are the ones that leak, and they run this
# script directly. On a copy, Settings shows the editor, script and ghostex:// rows as not registered
# (gpui_os_integration_has_* in apps/desktop/src/app/helpers/os_cli/macos_os_integration.rs read this
# plist); a test of those rows sets the variable for its build. No test relies on ghostex:// reaching a copy:
# isolated starts already left CFBundleURLTypes out, so the scheme always reaches the real app.
# An isolated start is a second app next to the real one, so it never claims, even with the variable set.
if [[ "${GHOSTEX_GPUI_OPEN_WITH_CLAIMS:-0}" != "1" || "${GHOSTEX_GPUI_ISOLATED_START:-0}" == "1" ]]; then
	/usr/bin/plutil -remove CFBundleDocumentTypes "$APP_INFO_PLIST_TMP"
	/usr/bin/plutil -remove CFBundleURLTypes "$APP_INFO_PLIST_TMP"
fi
if [[ ! -f "$APP_PATH/Contents/Info.plist" ]] || ! cmp -s "$APP_INFO_PLIST_TMP" "$APP_PATH/Contents/Info.plist"; then
	mv "$APP_INFO_PLIST_TMP" "$APP_PATH/Contents/Info.plist"
else
	rm -f "$APP_INFO_PLIST_TMP"
fi

helper_names=(
	"$APP_NAME Helper"
	"$APP_NAME Helper (Alerts)"
	"$APP_NAME Helper (GPU)"
	"$APP_NAME Helper (Plugin)"
	"$APP_NAME Helper (Renderer)"
)

for helper_name in "${helper_names[@]}"; do
	helper_app="$APP_PATH/Contents/Frameworks/$helper_name.app"
	helper_macos="$helper_app/Contents/MacOS"
	mkdir -p "$helper_macos"
	stage_file_if_changed "$GPUI_DIR/target/release/ghostex-gpui-cef-helper" "$helper_macos/$helper_name" 0755
	helper_plist_tmp="$(mktemp -t ghostex-gpui-helper-plist.XXXXXX)"
	cat >"$helper_plist_tmp" <<EOF_HELPER
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key>
	<string>$helper_name</string>
	<key>CFBundleIdentifier</key>
	<string>$GPUI_BUNDLE_ID.$(printf '%s' "$helper_name" | tr ' ()' '---')</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>$helper_name</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$GPUI_MARKETING_VERSION</string>
	<key>CFBundleVersion</key>
	<string>$GPUI_BUILD_VERSION</string>
	<key>LSMinimumSystemVersion</key>
	<string>15.0</string>
	<key>LSUIElement</key>
	<string>1</string>
</dict>
</plist>
EOF_HELPER
	if [[ ! -f "$helper_app/Contents/Info.plist" ]] || ! cmp -s "$helper_plist_tmp" "$helper_app/Contents/Info.plist"; then
		mv "$helper_plist_tmp" "$helper_app/Contents/Info.plist"
	else
		rm -f "$helper_plist_tmp"
	fi
done

stage_session_host_app
stage_gpui_lid_sleep_helper
stage_gpui_ghostex_editor_app
stage_gpui_ghostex_microphone_driver
stage_gpui_sparkle_framework_if_available

# CDXC:Release 2026-08-03:
# The GPUI shell consumes the CEF distribution pinned by cef-rs. Development
# bundles keep the framework in Contents/Frameworks. Release bundles keep only
# the small helper apps and seal the separately signed framework component into
# the on-demand manifest.

# Signing: an ad-hoc identity (-) runs the historical --deep re-sign; a
# certificate identity runs the inside-out hardened-runtime recipe in
# codesign-gpui-app.sh (macOS codesign-ghostex-host.sh port), and
# GHOSTEX_GPUI_NOTARIZE=1 notarizes and staples the app for distribution
# outside a DMG release.
# CDXC:Release 2026-11-14 WHY:
# A release that defers component signatures (GHOSTEX_GPUI_DEFER_APP_SIGNING=1, set by
# tooling/release-gpui/macos.sh with GHOSTEX_COMPONENT_SIGNATURES_DEFERRED=1) seals
# on-demand-resources.json unsigned here; its own signing step signs those records into the bundle,
# and only then does `macos.sh --phase sign-app` sign the bundle with this same recipe. Signing here
# would seal a manifest that is about to change.
if [[ "${GHOSTEX_GPUI_DEFER_APP_SIGNING:-0}" != "1" ]]; then
	sign_gpui_app_bundle
	notarize_and_staple_gpui_app_if_requested
	# rsync of this bundle's contents does not copy wrapper Finder flags, so the
	# staged .app must itself be a package. Launch Services treats a missing
	# bundle bit as kLSNoExecutableErr.
	/usr/bin/SetFile -a B "$APP_PATH"
fi

# CDXC:Release 2026-08-03:
# The GPUI macOS app retains CEF helper apps in every bundle. Development apps
# also embed the framework; release apps resolve the verified shared component.
printf 'Built %s for %s (%s)\n' "$APP_PATH" "$GHOSTEX_MACOS_ARCH" "$RUST_TARGET_ARCH"

if [[ "$RUN_APP" == "1" ]]; then
	open -n "$APP_PATH"
fi

# CDXC:Build 2026-11-24 WHY: staging bundles under build/macos.noindex/ carried the installed app's
# document claims (a test copy no longer does, CDXC:OsIntegration 2026-11-30 above); `.noindex` keeps Spotlight out, but LaunchServices can still register them and
# duplicate Ghostex in Finder's Open With menu (GitHub #738). Unregister them best-effort after
# packaging (and after `open -n`, which registers on launch); `open` and `cargo xtask start` still
# launch normally afterwards.
LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREGISTER" ]]; then
	shopt -s nullglob
	for staged_app in "$APP_BUILD_DIR"/Ghostex*.app; do
		"$LSREGISTER" -u "$staged_app" >/dev/null 2>&1 || true
	done
	shopt -u nullglob
	if [[ -d "$APP_PATH" && "$(basename "$APP_PATH")" != Ghostex*.app ]]; then
		"$LSREGISTER" -u "$APP_PATH" >/dev/null 2>&1 || true
	fi
fi
