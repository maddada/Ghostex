#!/usr/bin/env bash
set -euo pipefail

# Usage: macos.sh [--phase <name>] <version> [output-dir]
#
# CDXC:Release 2026-09-02: the GitHub Actions job used to run this
# script as one 24-minute step, so per-phase timing was invisible from the jobs
# API. The script is now a sequence of phase functions dispatched by `--phase`.
# Without `--phase` (or with `--phase all`) it runs every phase in the original
# order, in one process, exactly as before, so release-amend-existing.yml and
# local runs are unaffected.
#
# Every value a later phase needs is derived deterministically in the prologue
# below (paths, version, build number, identities), so no shell state has to be
# persisted between phase steps. The only prologue side effect that must not
# repeat is release_gpui_prepare_output (it wipes the output dir); it runs in
# `all`, `prepare` and `prepare-sources` only, and later phases require the dir
# to already exist.
#
# Phases, in order:
#   prepare        pinned references, code-server archives, remote gxserver
#                  packages, GhosttyKit; the same as prepare-sources followed
#                  by prepare-runtime
#   prepare-sources  pinned references and GhosttyKit only (no runtime archive)
#   prepare-runtime  code-server archives and remote gxserver packages
#   build-server   opt-in cargo pre-warm of server/ (never part of `all`)
#   stage-runtime  apps/desktop/scripts/prepare-macos-runtime.sh (or the
#                  prepared-runtime validation)
#   build-desktop  opt-in cargo pre-warm of apps/desktop/ (never part of `all`)
#   assemble       build-macos-app.sh (vite, cargo, Swift helper, bundle, sign),
#                  component publishing, bundle validation
#   symbols        keep the link map of the shipped ghostex-gpui, named by its Mach-O UUID (the
#                  build id crash reports carry), for a private Actions artifact; opt-in, never
#                  part of `all`, and it warns instead of failing
#   dmg            DMG creation, size budget, on-demand asset copy
#   notarize       notarytool submit + poll + staple
#   finalize       appcast, sealed checksum verification, manifest
#
# The two build-* phases run the exact cargo command, cwd, and env that
# prepare-macos-runtime.sh and build-macos-app.sh run later, so those scripts
# still execute their own cargo build unchanged and find every artifact fresh.
# The shipped binaries are always produced by the original command in the
# original position; the pre-warm only moves the compile time into its own
# step. They are opt-in so `all` stays byte-identical to the historical flow.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$SCRIPT_DIR/common.sh"
REPO_ROOT="$(release_gpui_repo_root)"
PHASE="all"
if [[ "${1:-}" == "--phase" ]]; then
	PHASE="${2:-}"
	[[ -n "$PHASE" ]] || {
		echo "Usage: macos.sh [--phase <name>] <version> [output-dir]" >&2
		exit 2
	}
	shift 2
fi
case "$PHASE" in
all | prepare | prepare-sources | prepare-runtime | build-server | stage-runtime | build-desktop | assemble | sign-app | symbols | publish-components | dmg | notarize | finalize) ;;
*)
	echo "Unknown macOS release phase: $PHASE" >&2
	echo "Expected one of: all prepare prepare-sources prepare-runtime build-server stage-runtime build-desktop assemble sign-app symbols publish-components dmg notarize finalize" >&2
	exit 2
	;;
esac
VERSION="${1:-}"
OUTPUT="${2:-$(release_gpui_default_output "$REPO_ROOT" "$VERSION" macos-arm64)}"
release_gpui_require_version "$VERSION"
release_gpui_require_command bun
release_gpui_require_command cargo
release_gpui_require_command codesign
release_gpui_require_command hdiutil
if [[ "$PHASE" == "all" || "$PHASE" == "prepare" || "$PHASE" == "prepare-sources" ]]; then
	release_gpui_prepare_output "$REPO_ROOT" "$OUTPUT"
else
	[[ -d "$OUTPUT" ]] || {
		echo "Release output $OUTPUT does not exist; run --phase prepare first" >&2
		exit 1
	}
fi

BUILD_NUMBER="$(release_gpui_build_number "$VERSION")"
SIGNING_IDENTITY="${GHOSTEX_CODE_SIGN_IDENTITY:-Developer ID Application: Mohamad Youssef (KTKP595G3B)}"
NOTARY_PROFILE="${GHOSTEX_NOTARY_PROFILE:-notarytool-profile}"
UPDATE_SPARKLE="${GHOSTEX_RELEASE_UPDATE_SPARKLE:-1}"
MACOS_STAGE="${GHOSTEX_MACOS_RELEASE_STAGE:-all}"
SPARKLE_ROOT="$($SCRIPT_DIR/prepare-sparkle.sh)"
SPARKLE_FRAMEWORK="$SPARKLE_ROOT/Sparkle.xcframework/macos-arm64_x86_64/Sparkle.framework"
REMOTE_ROOT="$REPO_ROOT/build/remote-gxserver-linux"
CODE_SERVER_COMPONENT_VERSION=""
CODE_SERVER_LINUX_X64_ARCHIVE=""
CODE_SERVER_LINUX_ARM64_ARCHIVE=""
CODE_SERVER_ARCHIVES_RESOLVED=0
GHOSTTY_ROOT="$REPO_ROOT/.dependencies/ghostty"
GHOSTTY_KIT="$GHOSTTY_ROOT/macos/GhosttyKit.xcframework"
APP_PATH="$REPO_ROOT/apps/desktop/build/macos.noindex/Ghostex.app"
INFO_PLIST="$APP_PATH/Contents/Info.plist"
DMG="$OUTPUT/ghostex-$VERSION-arm64.dmg"
ON_DEMAND_ROOT="$REPO_ROOT/build/on-demand-assets/$VERSION"
# The private symbol map (phase_symbols). Exported so every cargo build of the desktop crate (the
# build-desktop pre-warm and build-macos-app.sh's own build in assemble) links with the same
# arguments: apps/desktop/build.rs reruns when this variable changes, and a build that lacked it
# would relink ghostex-gpui without a map.
SYMBOLS_ROOT="$REPO_ROOT/build/release-symbols"
export GHOSTEX_LINK_MAP_DIR="${GHOSTEX_LINK_MAP_DIR:-$SYMBOLS_ROOT/link-maps}"

release_gpui_truthy() {
	case "$(printf '%s' "${1:-0}" | tr '[:upper:]' '[:lower:]')" in
	1 | true | yes | on) return 0 ;;
	*) return 1 ;;
	esac
}

USE_PREPARED_RUNTIME=0
USE_PREBUILT_RUST=0
SKIP_PREPARE_REFERENCES=0
# `--timings` only writes target/cargo-timings/*.html; it is not a rustc flag,
# so the later build inside the packaging scripts still finds every artifact
# fresh. Opt-in (GHOSTEX_CARGO_TIMINGS=1) from the release workflow.
CARGO_TIMINGS_ARGS=()
release_gpui_truthy "${GHOSTEX_CARGO_TIMINGS:-0}" && CARGO_TIMINGS_ARGS=(--timings)
release_gpui_truthy "${GHOSTEX_MACOS_USE_PREPARED_RUNTIME:-0}" && USE_PREPARED_RUNTIME=1
release_gpui_truthy "${GHOSTEX_GPUI_USE_PREBUILT_RUST:-0}" && USE_PREBUILT_RUST=1
release_gpui_truthy "${GHOSTEX_MACOS_SKIP_PREPARE_REFERENCES:-0}" && SKIP_PREPARE_REFERENCES=1

# Resolves the Linux code-server component archives the runtime stage seals.
# In `all` this runs once, right after prepare-references (which initializes
# the code-server submodule the identity script reads); the stage-runtime
# phase re-derives the same values when it runs in its own process.
resolve_code_server_archives() {
	if [[ "$USE_PREPARED_RUNTIME" != "1" ]]; then
		CODE_SERVER_COMPONENT_VERSION="$(node "$SCRIPT_DIR/code-server-component-identity.mjs" --root "$REPO_ROOT/.dependencies/code-server")"
		CODE_SERVER_LINUX_X64_ARCHIVE="${GHOSTEX_ON_DEMAND_CODE_SERVER_LINUX_X64_ARCHIVE:-$REPO_ROOT/build/runtime-artifacts/code-server-x64/code-server-$CODE_SERVER_COMPONENT_VERSION-linux-x64.tar.gz}"
		CODE_SERVER_LINUX_ARM64_ARCHIVE="${GHOSTEX_ON_DEMAND_CODE_SERVER_LINUX_ARM64_ARCHIVE:-$REPO_ROOT/build/runtime-artifacts/code-server-arm64/code-server-$CODE_SERVER_COMPONENT_VERSION-linux-arm64.tar.gz}"
		[[ -f "$CODE_SERVER_LINUX_X64_ARCHIVE" ]] || {
			echo "macOS release requires Linux x64 code-server archive: $CODE_SERVER_LINUX_X64_ARCHIVE" >&2
			exit 1
		}
		[[ -f "$CODE_SERVER_LINUX_ARM64_ARCHIVE" ]] || {
			echo "macOS release requires Linux arm64 code-server archive: $CODE_SERVER_LINUX_ARM64_ARCHIVE" >&2
			exit 1
		}
	fi
	CODE_SERVER_ARCHIVES_RESOLVED=1
}

# CDXC:Release 2026-10-07 WHY:
# `prepare` is split into the part that reads only the checkout (references,
# GhosttyKit) and the part that reads the runtime artifacts other jobs of the
# run produce (the Linux code-server archives, the remote gxserver packages,
# which it would otherwise build locally). The release job runs
# prepare-sources and the gxserver cargo build before it awaits those
# artifacts, instead of polling for them first (411 s idle in 10.14.0, run
# 37558383921). `prepare` and `all` keep the original order.
prepare_references() {
	if [[ "$SKIP_PREPARE_REFERENCES" != "1" ]]; then
		"$SCRIPT_DIR/prepare-references.sh"
	fi
}

prepare_runtime_inputs() {
	resolve_code_server_archives
	if [[ ! -x "$REMOTE_ROOT/x64/package/bin/gxserver" || ! -x "$REMOTE_ROOT/arm64/package/bin/gxserver" ]]; then
		"$REPO_ROOT/tooling/build-remote-gxserver-linux-release.sh" --arch all
	fi
}

phase_prepare() {
	prepare_references
	prepare_runtime_inputs
	prepare_ghosttykit
}

phase_prepare_sources() {
	prepare_references
	prepare_ghosttykit
}

phase_prepare_runtime() {
	prepare_runtime_inputs
}

# CDXC:Release 2026-11-18 WHY: crash #653: `zig build` without `-Doptimize` is a Debug build, and
# every release through 11.9.0 shipped a Debug GhosttyKit (unoptimized terminal code with Debug
# safety checks). Every other Ghostty and zmx build path passes ReleaseSafe (build.rs,
# build-libghostty-vt.sh, prepare-macos-runtime.sh, TERMINAL-SHADERS.md). The same flags are
# duplicated in macos-prerequisite.sh and warm-rust-build-cache.yml, and the GhosttyKit cache key
# names the mode (`-releasesafe-`) so a cached Debug kit is never restored. Change all of them
# together.
prepare_ghosttykit() {
	if [[ "$USE_PREBUILT_RUST" != "1" && ! -d "$GHOSTTY_KIT" ]]; then
		GHOSTTY_ZIG="${GHOSTEX_ZIG:-${ZIG:-}}"
		[[ -x "$GHOSTTY_ZIG" ]] || {
			echo "Zig 0.17.1 is required to build GhosttyKit" >&2
			exit 1
		}
		[[ "$("$GHOSTTY_ZIG" version)" == "0.17.1" ]] || {
			echo "GhosttyKit requires Zig 0.17.1" >&2
			exit 1
		}
		GHOSTTY_DEVELOPER_DIR="$(xcode-select -p)"
		GHOSTTY_SDKROOT="$(DEVELOPER_DIR="$GHOSTTY_DEVELOPER_DIR" xcrun --sdk macosx --show-sdk-path)"
		(
			cd "$GHOSTTY_ROOT"
			env \
				DEVELOPER_DIR="$GHOSTTY_DEVELOPER_DIR" \
				SDKROOT="$GHOSTTY_SDKROOT" \
				GHOSTTY_METAL_DEVELOPER_DIR="$GHOSTTY_DEVELOPER_DIR" \
				"$GHOSTTY_ZIG" build \
				-Demit-xcframework \
				-Dxcframework-target=universal \
				-Demit-macos-app=false \
				-Doptimize=ReleaseSafe
		)
	fi
	if [[ "$USE_PREBUILT_RUST" != "1" ]]; then
		[[ -d "$GHOSTTY_KIT" ]] || {
			echo "GhosttyKit build did not produce $GHOSTTY_KIT" >&2
			exit 1
		}
	fi
}

# Opt-in pre-warm of the server crates. Mirrors build_gxserver_rust_if_needed
# in apps/desktop/scripts/prepare-macos-runtime.sh: same cargo resolution
# (GXSERVER_RUST_CARGO, then CARGO, then PATH), same manifest, same target for
# GHOSTEX_MACOS_ARCH=arm64, same GHOSTEX_GPUI_MARKETING_VERSION (the only env
# server/build.rs reads), and the same cwd, the server crate.
# CDXC:Release 2026-10-19 WHY: this pre-warm ran from the repo root while that script has built from inside server/ since 2026-09-02, so it missed server/rust-toolchain.toml and server/.cargo/config.toml: it compiled with the runner's default Rust, and stage-runtime then installed the pinned 1.95.0 and recompiled all 272 units (4.8-7.7 minutes lost in every release, for example 10.26.0 run 39117676218).
phase_build_server() {
	if [[ "$USE_PREPARED_RUNTIME" == "1" ]]; then
		echo "Prepared macOS runtime is in use; nothing to pre-build for gxserver."
		return 0
	fi
	local gxserver_root cargo_bin
	gxserver_root="${GXSERVER_RS_ROOT:-$REPO_ROOT/server}"
	cargo_bin="${GXSERVER_RUST_CARGO:-${CARGO:-}}"
	if [[ -z "$cargo_bin" ]]; then
		cargo_bin="$(command -v cargo)"
	fi
	(
		cd "$gxserver_root"
		GHOSTEX_GPUI_MARKETING_VERSION="$VERSION" \
			"$cargo_bin" build --release --bins --manifest-path "$gxserver_root/Cargo.toml" --target aarch64-apple-darwin ${CARGO_TIMINGS_ARGS[@]+"${CARGO_TIMINGS_ARGS[@]}"}
	)
}

phase_stage_runtime() {
	if [[ "$CODE_SERVER_ARCHIVES_RESOLVED" != "1" ]]; then
		resolve_code_server_archives
	fi
	# Prepare the GPUI-owned runtime tree and seal the on-demand checksums without
	# invoking the retired Swift host build.
	if [[ "$USE_PREPARED_RUNTIME" == "1" ]]; then
		PREPARED_WEB="$REPO_ROOT/apps/desktop/runtime/macos/Web"
		for required_path in \
			"$PREPARED_WEB/bin/zmx" \
			"$PREPARED_WEB/on-demand-resources.json" \
			"$PREPARED_WEB/gxserver/bin/gxserver" \
			"$REPO_ROOT/apps/desktop/runtime/macos/CLI/ghostex" \
			"$REPO_ROOT/build/on-demand-components/components.json" \
			"$REPO_ROOT/build/on-demand-assets/$VERSION/gxserver-linux-x64.tar.gz" \
			"$REPO_ROOT/build/on-demand-assets/$VERSION/gxserver-linux-arm64.tar.gz"; do
			[[ -e "$required_path" ]] || {
				echo "Prepared macOS runtime is missing $required_path" >&2
				exit 1
			}
		done
		node "$REPO_ROOT/tooling/release-gpui/on-demand-manifest.mjs" validate-macos \
			--manifest "$PREPARED_WEB/on-demand-resources.json"
		echo "Using checksum-bound prepared macOS runtime for $VERSION."
	else
		GHOSTEX_MACOS_ARCH=arm64 \
			GHOSTEX_ALLOW_MISSING_OPTIONAL_SUBMODULES=0 \
			GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES=1 \
			GHOSTEX_REMOTE_GXSERVER_LINUX_X64_PACKAGE="$REMOTE_ROOT/x64/package" \
			GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_PACKAGE="$REMOTE_ROOT/arm64/package" \
			GHOSTEX_ON_DEMAND_CODE_SERVER_LINUX_X64_ARCHIVE="$CODE_SERVER_LINUX_X64_ARCHIVE" \
			GHOSTEX_ON_DEMAND_CODE_SERVER_LINUX_ARM64_ARCHIVE="$CODE_SERVER_LINUX_ARM64_ARCHIVE" \
			GHOSTEX_CODE_SERVER_COMPONENT_VERSION="$CODE_SERVER_COMPONENT_VERSION" \
			GHOSTEX_ON_DEMAND_ASSETS=1 \
			GHOSTEX_GPUI_MARKETING_VERSION="$VERSION" \
			"$REPO_ROOT/apps/desktop/scripts/prepare-macos-runtime.sh"
	fi
}

# Opt-in pre-warm of the desktop crate. Mirrors the cargo step inside
# apps/desktop/scripts/build-macos-rust.sh (run by build-macos-app.sh): cwd
# apps/desktop, CEF_PATH exported to the crate-local cef-cache, the same two
# binaries, and the same environment block phase_assemble hands that script
# (keep the two lists identical) so every rerun-if-env-changed input matches
# and the later build is a no-op.
# CDXC:Release 2026-10-19 WHY: the pre-warm built `--bins`, which also compiled and linked the smoke and demo binaries and the Windows installer that the bundle never ships (build-macos-rust.sh dropped them on 2026-09-04).
phase_build_desktop() {
	if [[ "$USE_PREBUILT_RUST" == "1" ]]; then
		echo "Prebuilt GPUI Rust binaries are in use; nothing to pre-build for ghostex-gpui."
		return 0
	fi
	(
		cd "$REPO_ROOT/apps/desktop"
		export CEF_PATH="$REPO_ROOT/apps/desktop/build/cef-cache"
		GHOSTEX_MACOS_ARCH=arm64 \
			GHOSTEX_GPUI_APP_NAME=Ghostex \
			GHOSTEX_GPUI_BUNDLE_ID=com.madda.ghostex.host \
			GHOSTEX_GPUI_MARKETING_VERSION="$VERSION" \
			GHOSTEX_GPUI_BUILD_VERSION="$BUILD_NUMBER" \
			GHOSTEX_GPUI_SPARKLE_FEED_URL=https://raw.githubusercontent.com/maddada/Ghostex/main/appcast.xml \
			GHOSTEX_GPUI_SPARKLE_FRAMEWORK="$SPARKLE_FRAMEWORK" \
			GHOSTEX_REQUIRE_SPARKLE=1 \
			GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES=1 \
			GHOSTEX_REMOTE_GXSERVER_LINUX_X64_PACKAGE="$REMOTE_ROOT/x64/package" \
			GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_PACKAGE="$REMOTE_ROOT/arm64/package" \
			GHOSTEX_ON_DEMAND_ASSETS=1 \
			GHOSTEX_GPUI_SIGN_IDENTITY="$SIGNING_IDENTITY" \
			GHOSTEX_GPUI_SIGN_TIMESTAMP_FLAG=--timestamp \
			cargo build --release --bin ghostex-gpui --bin ghostex-gpui-cef-helper ${CARGO_TIMINGS_ARGS[@]+"${CARGO_TIMINGS_ARGS[@]}"}
	)
}

phase_assemble() {
	GHOSTEX_MACOS_ARCH=arm64 \
		GHOSTEX_GPUI_APP_NAME=Ghostex \
		GHOSTEX_GPUI_BUNDLE_ID=com.madda.ghostex.host \
		GHOSTEX_GPUI_MARKETING_VERSION="$VERSION" \
		GHOSTEX_GPUI_BUILD_VERSION="$BUILD_NUMBER" \
		GHOSTEX_GPUI_SPARKLE_FEED_URL=https://raw.githubusercontent.com/maddada/Ghostex/main/appcast.xml \
		GHOSTEX_GPUI_SPARKLE_FRAMEWORK="$SPARKLE_FRAMEWORK" \
		GHOSTEX_REQUIRE_SPARKLE=1 \
		GHOSTEX_REQUIRE_REMOTE_GXSERVER_LINUX_PACKAGES=1 \
		GHOSTEX_REMOTE_GXSERVER_LINUX_X64_PACKAGE="$REMOTE_ROOT/x64/package" \
		GHOSTEX_REMOTE_GXSERVER_LINUX_ARM64_PACKAGE="$REMOTE_ROOT/arm64/package" \
		GHOSTEX_ON_DEMAND_ASSETS=1 \
		GHOSTEX_GPUI_SIGN_IDENTITY="$SIGNING_IDENTITY" \
		GHOSTEX_GPUI_SIGN_TIMESTAMP_FLAG=--timestamp \
		GHOSTEX_GPUI_DEFER_APP_SIGNING="$(signatures_deferred && echo 1 || echo 0)" \
		GHOSTEX_GPUI_OPEN_WITH_CLAIMS=1 \
		"$REPO_ROOT/apps/desktop/scripts/build-macos-app.sh"

	# A deferred release stops here: its signing step signs the component records, then the
	# sign-app and publish-components phases finish what the rest of this phase does.
	if signatures_deferred; then
		return 0
	fi
	phase_publish_components
	validate_assembled_app
}

# CDXC:Release 2026-11-14 DECISION:
# User (Q3121): no step that runs build tooling holds GHOSTEX_COMPONENT_SIGNING_KEY. With
# GHOSTEX_COMPONENT_SIGNATURES_DEFERRED=1 the release workflow runs `assemble` (vite, cargo, the
# bundle, its components recorded and sealed unsigned) without the key, signs the records in a step
# of its own (sign-component-records.mjs), then runs `sign-app` (codesign and the checks, no key)
# and `publish-components` (the uploads, with the key, nothing built). `all` and an assemble run
# without the variable keep the historical single-step order.
signatures_deferred() {
	[[ "${GHOSTEX_COMPONENT_SIGNATURES_DEFERRED:-0}" == "1" ]]
}

# Prints the Mach-O UUID of a binary's arm64 slice as 32 lowercase hex digits, the form crash
# reports print as "build id" (apps/desktop/src/crash_report/native.rs drops the dashes).
macho_build_id() {
	/usr/bin/dwarfdump --uuid --arch arm64 "$1" 2>/dev/null |
		awk '$1 == "UUID:" { gsub("-", "", $2); print tolower($2); exit }'
}

# Every section of a binary's arm64 slice as "segment section address size" (hex, lowercase, no
# leading zeros), so ld64's link map (`# Sections:`) and the binary compare line for line.
macho_sections() {
	/usr/bin/otool -arch arm64 -l "$1" | awk '
		function norm(v) { v = tolower(v); sub(/^0x0*/, "", v); return v == "" ? "0" : v }
		$1 == "sectname" { sect = $2 }
		$1 == "segname" && sect != "" { seg = $2 }
		$1 == "addr" && sect != "" { addr = $2 }
		$1 == "size" && sect != "" { print seg, sect, norm(addr), norm($2); sect = "" }
	' | LC_ALL=C sort
}

link_map_sections() {
	awk '
		function norm(v) { v = tolower(v); sub(/^0x0*/, "", v); return v == "" ? "0" : v }
		/^# Sections:/ { in_sections = 1; next }
		in_sections && /^# Address/ { next }
		in_sections && /^#/ { exit }
		in_sections && NF >= 4 { print $3, $4, norm($1), norm($2) }
	' "$1" | LC_ALL=C sort
}

symbols_warn() {
	echo "::warning::No symbol map kept for this build: $1"
	if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
		echo "- Symbol map: not kept ($1)" >>"$GITHUB_STEP_SUMMARY"
	fi
}

# CDXC:CrashReports 2026-11-18 WHY: crash #653 was mapped by hand because the shipped executable
# has no symbol table. ld64 writes a link map of ghostex-gpui while linking it
# (GHOSTEX_LINK_MAP_DIR, apps/desktop/build.rs), and this phase keeps it beside the build id a
# crash report prints, for a private Actions artifact (release-gpui-macos.yml) that never ships in
# the app or on the GitHub release. The map is kept only when every section it lists matches the
# shipped binary (same addresses and sizes), so it can never describe another build. A missing or
# mismatched map (for example when kache restored the linked executable, so ld64 never ran) only
# warns: symbols must not hold back a release.
phase_symbols() {
	local shipped="$APP_PATH/Contents/MacOS/Ghostex"
	local link_map="$GHOSTEX_LINK_MAP_DIR/ghostex-gpui.map"
	local out="$SYMBOLS_ROOT/macos-arm64"
	local build_id binary_sections map_sections text_vmaddr
	rm -rf "$out"
	if [[ ! -f "$shipped" ]]; then
		symbols_warn "the app bundle has no $shipped (run --phase assemble first)"
		return 0
	fi
	if [[ ! -s "$link_map" ]]; then
		symbols_warn "ld64 wrote no link map at $link_map"
		return 0
	fi
	build_id="$(macho_build_id "$shipped")"
	if [[ ! "$build_id" =~ ^[0-9a-f]{32}$ ]]; then
		symbols_warn "could not read the Mach-O UUID of $shipped"
		return 0
	fi
	binary_sections="$(macho_sections "$shipped")"
	map_sections="$(link_map_sections "$link_map")"
	if [[ -z "$map_sections" || "$binary_sections" != "$map_sections" ]]; then
		symbols_warn "the link map's sections do not match the shipped binary (a map from another link)"
		diff <(printf '%s\n' "$map_sections") <(printf '%s\n' "$binary_sections") | head -20 || true
		return 0
	fi
	mkdir -p "$out"
	cp "$link_map" "$out/ghostex-gpui.map"
	text_vmaddr="$(/usr/bin/otool -arch arm64 -l "$shipped" | awk '$1 == "segname" && $2 == "__TEXT" { getline; print $2; exit }')"
	printf '%s\n' "$build_id" >"$out/build-id.txt"
	# Also keep the pre-strip debug names of bundled helpers (zmx, GhostexEditor) in the same
	# private symbols artifact so helper crashes can still be symbolicated.
	local helper_symbols_out="$out/helpers"
	local zmx_symbols_dir="$SYMBOLS_ROOT/helper-symbols/zmx-arm64"
	local editor_dist_dir="$REPO_ROOT/apps/editor/dist"
	local zmx_shipped="$APP_PATH/Contents/Resources/Web/gxserver/bin/zmx"
	local editor_shipped="$APP_PATH/Contents/Resources/GhostexEditor.app/Contents/MacOS/GhostexEditor"
	if [[ -d "$zmx_symbols_dir" || -d "$editor_dist_dir/GhostexEditor.dSYM" || -s "$editor_dist_dir/GhostexEditor.symbols.txt" ]]; then
		mkdir -p "$helper_symbols_out"
		if [[ -d "$zmx_symbols_dir/zmx.dSYM" ]]; then
			cp -R "$zmx_symbols_dir/zmx.dSYM" "$helper_symbols_out/zmx.dSYM"
		fi
		if [[ -s "$zmx_symbols_dir/zmx.symbols.txt" ]]; then
			cp "$zmx_symbols_dir/zmx.symbols.txt" "$helper_symbols_out/zmx.symbols.txt"
		fi
		if [[ -f "$zmx_shipped" ]]; then
			macho_build_id "$zmx_shipped" >"$helper_symbols_out/zmx-build-id.txt" || true
		fi
		if [[ -d "$editor_dist_dir/GhostexEditor.dSYM" ]]; then
			cp -R "$editor_dist_dir/GhostexEditor.dSYM" "$helper_symbols_out/GhostexEditor.dSYM"
		fi
		if [[ -s "$editor_dist_dir/GhostexEditor.symbols.txt" ]]; then
			cp "$editor_dist_dir/GhostexEditor.symbols.txt" "$helper_symbols_out/GhostexEditor.symbols.txt"
		fi
		if [[ -f "$editor_shipped" ]]; then
			macho_build_id "$editor_shipped" >"$helper_symbols_out/GhostexEditor-build-id.txt" || true
		fi
	fi
	cat >"$out/README.txt" <<EOF
Ghostex $VERSION (build $BUILD_NUMBER) for macOS arm64, commit ${GITHUB_SHA:-unknown}
Build id (Mach-O UUID of Ghostex.app/Contents/MacOS/Ghostex): $build_id
__TEXT vmaddr: $text_vmaddr

ghostex-gpui.map is ld64's link map of this exact executable: every symbol it placed, with its
address and size (# Symbols:), GhosttyKit's included. The shipped executable is stripped, so this
is the only place its names live. A crash report frame "Ghostex +0xOFFSET" is at address
(__TEXT vmaddr + OFFSET); its function is the last # Symbols: entry at or below that address.
EOF
	echo "Kept the link map of build id $build_id ($(du -h "$out/ghostex-gpui.map" | cut -f1)) in $out"
	if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
		echo "build_id=$build_id" >>"$GITHUB_OUTPUT"
	fi
	if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
		echo "- Symbol map: kept for build id $build_id (private artifact ghostex-symbols-$VERSION-macos-arm64-$build_id)" >>"$GITHUB_STEP_SUMMARY"
	fi
}

phase_sign_app() {
	[[ -d "$APP_PATH" ]] || {
		echo "GPUI build did not produce $APP_PATH (run --phase assemble first)" >&2
		exit 1
	}
	# The same recipe build-macos-app.sh runs when it signs the bundle itself (sign_gpui_app_bundle).
	/usr/bin/xattr -cr "$APP_PATH"
	GHOSTEX_GPUI_SIGN_IDENTITY="$SIGNING_IDENTITY" \
		GHOSTEX_GPUI_SIGN_TIMESTAMP_FLAG=--timestamp \
		GHOSTEX_GPUI_LID_SLEEP_HELPER_LABEL=com.madda.ghostex.host.LidSleepHelper \
		GHOSTEX_GPUI_HELPER_APP_GLOB="Ghostex Helper*.app" \
		/bin/bash "$REPO_ROOT/apps/desktop/scripts/codesign-gpui-app.sh" "$APP_PATH"
	validate_assembled_app
}

phase_publish_components() {
	COMPONENT_MANIFEST="$REPO_ROOT/build/on-demand-components/components.json"
	# Both are optional components: the bundle ships without them (the app loads the CEF framework
	# at run time) and downloads one only when the user installs it, so each must be published.
	for component in code-server cef; do
		component_version="$(COMPONENT="$component" node -e '
const fs = require("fs");
const manifest = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
const version = (manifest.components ?? manifest)[process.env.COMPONENT]?.componentVersion;
if (!version) process.exit(1);
process.stdout.write(version);
' "$COMPONENT_MANIFEST")"
		PUBLISH_ARGS=(
			node "$REPO_ROOT/tooling/release-gpui/publish-component.mjs"
			--component "$component"
			--version "$component_version"
			--asset-dir "$REPO_ROOT/build/on-demand-components/assets"
			--output "$COMPONENT_MANIFEST"
		)
		if [[ "$component" == "code-server" ]]; then
			PUBLISH_ARGS+=(--require-platforms darwin-arm64,linux-x64,linux-arm64 --require-sha256-sidecars)
		fi
		"${PUBLISH_ARGS[@]}"
	done
}

validate_assembled_app() {
	[[ -d "$APP_PATH" ]] || {
		echo "GPUI build did not produce $APP_PATH" >&2
		exit 1
	}
	# The shared app builder marks its staging wrapper as a Finder package for
	# local rsync installs. Distribution bundles must not carry FinderInfo or any
	# other extended attributes into the strict signature/notarization gate.
	/usr/bin/xattr -cr "$APP_PATH"
	[[ "$(plutil -extract CFBundleIdentifier raw "$INFO_PLIST")" == "com.madda.ghostex.host" ]]
	[[ "$(plutil -extract CFBundleName raw "$INFO_PLIST")" == "Ghostex" ]]
	[[ "$(plutil -extract CFBundleExecutable raw "$INFO_PLIST")" == "Ghostex" ]]
	[[ "$(plutil -extract CFBundleShortVersionString raw "$INFO_PLIST")" == "$VERSION" ]]
	[[ "$(plutil -extract CFBundleVersion raw "$INFO_PLIST")" == "$BUILD_NUMBER" ]]
	[[ "$(plutil -extract SUFeedURL raw "$INFO_PLIST")" == "https://raw.githubusercontent.com/maddada/Ghostex/main/appcast.xml" ]]
	[[ "$(plutil -extract SUEnableAutomaticChecks raw "$INFO_PLIST")" == "true" ]]
	# CDXC:OsIntegration 2026-11-30 WHY: build-macos-app.sh leaves the document and ghostex:// claims out of
	# every build not marked GHOSTEX_GPUI_OPEN_WITH_CLAIMS=1 (so test copies stay out of Finder's Open With);
	# a release that lost the variable would ship an app nothing can open files or links with.
	plutil -extract CFBundleDocumentTypes.0 xml1 -o /dev/null "$INFO_PLIST"
	[[ "$(plutil -extract CFBundleURLTypes.0.CFBundleURLSchemes.0 raw "$INFO_PLIST")" == "ghostex" ]]
	# Without its session host app gxserver copies the whole app for sessions, which Finder's Open With then lists too (CDXC:Zmx in apps/desktop/scripts/session-host-app.sh).
	[[ "$(plutil -extract CFBundleVersion raw "$APP_PATH/Contents/Helpers/GhostexSessionHost.app/Contents/Info.plist")" == "0" ]]
	codesign --verify --deep --strict --verbose=2 "$APP_PATH"
	node --input-type=module -e \
		'import { validateMacosAppBundle } from "./tooling/validate-macos-app-bundle.mjs"; await validateMacosAppBundle({ appName: "Ghostex", appPath: process.argv[1], arch: "arm64" });' \
		"$APP_PATH"
}

# CDXC:Onboarding 2026-11-11 DECISION:
# User, on the first-run page (step 1, install): the DMG window shows a drag-to-Applications picture,
# "a nice looking picture matching ghostex.dev". The picture is tooling/release-gpui/dmg/background.tiff
# (1x and 2x in one TIFF, from the first-run art thread's dmg-with-instruction PNGs; to change it, replace
# that file with `tiffutil -cathidpicheck new.png new@2x.png -out a.tiff && tiffcp -r 16 -c jpeg:r:92 a.tiff
# tooling/release-gpui/dmg/background.tiff`, 660 by 400 points, RGB 4:4:4 JPEG-in-TIFF). Finder reads the window size, icon places
# and background from a .DS_Store that points into the mounted volume, so it is written on the read-write
# image, mounted out of sight (-nobrowse), by dmg/layout.py with the two packages dmgbuild uses, vendored
# unchanged in dmg/vendor/ (no network during the release).
# CDXC:Release 2026-11-11 DECISION: the background is best effort (the coordinator, for tonight's release:
# "the release must not fail on it"). Any failure (no python3, the vendored packages, the mount, the
# layout script) prints one warning, removes what the attempt made (the staged .background, a mount, the
# half-made image) and builds the plain image exactly as before the background existed; only a layout that
# finished may change the image. A failure of the plain `hdiutil create` itself is the retry loop's, as before.
DMG_LAYOUT_MOUNT=""

release_gpui_dmg_layout_cleanup() {
	local stage="$1" rw_image="$2"
	if [[ -n "$DMG_LAYOUT_MOUNT" ]]; then
		release_gpui_forget_mounted_app "$DMG_LAYOUT_MOUNT"
		hdiutil detach -quiet "$DMG_LAYOUT_MOUNT" 2>/dev/null ||
			hdiutil detach -quiet -force "$DMG_LAYOUT_MOUNT" 2>/dev/null || true
		rmdir "$DMG_LAYOUT_MOUNT" 2>/dev/null || true
		DMG_LAYOUT_MOUNT=""
	fi
	rm -rf "$stage/.background"
	rm -f "$rw_image"
}

# The read-write image with the background and the window layout. Returns non-zero, with the reason in
# DMG_LAYOUT_FAILURE, at the first step that fails; it runs inside an `if`, where `set -e` does not apply.
release_gpui_dmg_rw_image_with_layout() {
	local stage="$1" rw_image="$2"
	DMG_LAYOUT_FAILURE=""
	command -v python3 >/dev/null || {
		DMG_LAYOUT_FAILURE="python3 is not on PATH"
		return 1
	}
	[[ -f "$SCRIPT_DIR/dmg/background.tiff" && -f "$SCRIPT_DIR/dmg/layout.py" ]] || {
		DMG_LAYOUT_FAILURE="dmg/background.tiff or dmg/layout.py is missing"
		return 1
	}
	rm -rf "$stage/.background"
	mkdir "$stage/.background" &&
		cp "$SCRIPT_DIR/dmg/background.tiff" "$stage/.background/background.tiff" &&
		chflags hidden "$stage/.background" || {
		DMG_LAYOUT_FAILURE="the background could not be staged"
		return 1
	}
	hdiutil create -volname Ghostex -srcfolder "$stage" -fs APFS -format UDRW "$rw_image" || {
		DMG_LAYOUT_FAILURE="hdiutil create failed"
		return 1
	}
	DMG_LAYOUT_MOUNT="$(mktemp -d "$STAGE_ROOT/mount-XXXXXX")" || {
		DMG_LAYOUT_FAILURE="no mount folder"
		return 1
	}
	hdiutil attach -quiet -nobrowse -noautoopen -noverify -mountpoint "$DMG_LAYOUT_MOUNT" "$rw_image" || {
		DMG_LAYOUT_FAILURE="the read-write image did not mount"
		return 1
	}
	# -B: no __pycache__ written into the checkout's dmg/vendor/.
	python3 -I -B "$SCRIPT_DIR/dmg/layout.py" "$DMG_LAYOUT_MOUNT" || {
		DMG_LAYOUT_FAILURE="dmg/layout.py failed"
		return 1
	}
	sync
	release_gpui_forget_mounted_app "$DMG_LAYOUT_MOUNT"
	hdiutil detach -quiet "$DMG_LAYOUT_MOUNT" || {
		DMG_LAYOUT_FAILURE="the read-write image did not unmount"
		return 1
	}
	rmdir "$DMG_LAYOUT_MOUNT" 2>/dev/null || true
	DMG_LAYOUT_MOUNT=""
	rm -rf "$stage/.background"
}

# The read-write image the DMG is converted from: with the background when that works, otherwise the
# plain one, made the way it was before the background existed.
release_gpui_dmg_rw_image() {
	local stage="$1" rw_image="$2"
	if release_gpui_dmg_rw_image_with_layout "$stage" "$rw_image"; then
		echo "DMG window background added."
		return 0
	fi
	echo "warning: DMG window background skipped ($DMG_LAYOUT_FAILURE); building the DMG without it." >&2
	release_gpui_dmg_layout_cleanup "$stage" "$rw_image"
	hdiutil create -volname Ghostex -srcfolder "$stage" -fs APFS -format UDRW "$rw_image"
}

phase_dmg() {
	[[ -d "$APP_PATH" ]] || {
		echo "Signed app bundle is missing: $APP_PATH (run --phase assemble first)" >&2
		exit 1
	}
	STAGE_ROOT="$REPO_ROOT/build/release-gpui/macos-staging.noindex"
	mkdir -p "$STAGE_ROOT"
	STAGE="$(mktemp -d "$STAGE_ROOT/stage-XXXXXX")"
	# The read-write image sits next to the stage, never inside it, because the stage is the image's source folder.
	RW_IMAGE="$STAGE.rw.dmg"
	trap 'release_gpui_dmg_layout_cleanup "$STAGE" "$RW_IMAGE"; rm -rf "$STAGE" "$RW_IMAGE"' EXIT
	ditto "$APP_PATH" "$STAGE/Ghostex.app"
	ln -s /Applications "$STAGE/Applications"
	# CDXC:Release 2026-08-22:
	# `hdiutil create` attaches a device to read the staging folder, and another
	# process on the runner — Spotlight indexing the stage it has just seen appear,
	# or a leftover attachment — can hold it and fail the whole macOS build with
	# "Resource busy" minutes after the app was signed and validated. 7.13.0 lost a
	# 30-minute build to exactly that, and the retry produced the DMG. Bounded, and
	# the partial image is removed first so a retry never reads a stale file.
	# CDXC:Release 2026-10-22 WHY: ULMO (LZMA) instead of the default UDZO (zlib) took the 10.28.0 DMG from 110.6 MB to 76.4 MB; ULMO opens on macOS 10.15 and later, well under the app's 15.0 minimum, and Sparkle updates mount the same DMG. Building a read-write APFS image and converting it replaces the one-step `hdiutil create -format ULMO` (2026-10-20), which left about 3 MB of unused gaps: on the 10.29.0 app the one-step DMG was 76.2 MB, build-then-convert with the default 1 MiB chunks 72.7 MB, and with 4 MiB chunks 68.8 MB. `udif-chunk-size` counts 512-byte sectors and is undocumented (found in the DiskImages framework); hdiutil accepts 512 to 2,097,152, but the reader rejects chunks above 4 MiB, so 8192 is the ceiling. hdiutil silently ignores image keys it does not know, so an hdiutil without this key still produces a valid DMG with 1 MiB chunks. The volume must stay case-insensitive APFS: release-final-verify.mjs opens the mounted app as `ghostex.app`.
	# CDXC:Release 2026-10-22 DECISION: the user chose 4 MiB LZMA chunks (`-imagekey udif-chunk-size=8192`) knowing it relies on an undocumented hdiutil key. The mount test applies to supported macOS versions, now 15.0 and later.
	for attempt in 1 2 3; do
		rm -f "$RW_IMAGE" "$DMG"
		if release_gpui_dmg_rw_image "$STAGE" "$RW_IMAGE" &&
			hdiutil convert "$RW_IMAGE" -format ULMO -imagekey udif-chunk-size=8192 -o "$DMG"; then
			break
		fi
		if [[ "$attempt" == 3 ]]; then
			echo "hdiutil create/convert failed after $attempt attempts" >&2
			exit 1
		fi
		echo "hdiutil create/convert failed (attempt $attempt); retrying" >&2
		sleep "$((attempt * 10))"
	done
	rm -f "$RW_IMAGE"
	release_gpui_assert_dmg_budget "$DMG"

	for name in gxserver-linux-x64.tar.gz gxserver-linux-arm64.tar.gz; do
		[[ -f "$ON_DEMAND_ROOT/$name" ]] || {
			echo "Missing on-demand asset: $name" >&2
			exit 1
		}
	done

	if [[ "$MACOS_STAGE" == "build-sign" ]]; then
		release_gpui_write_manifest \
			"$OUTPUT" \
			macos-arm64-signed \
			"$VERSION" \
			"$DMG"
		printf 'Built signed, unstapled GPUI macOS payload in %s\n' "$OUTPUT"
		exit 0
	fi
}

phase_notarize() {
	if [[ "$MACOS_STAGE" == "build-sign" ]]; then
		printf 'GHOSTEX_MACOS_RELEASE_STAGE=build-sign ends at the DMG phase; skipping notarization.\n'
		exit 0
	fi
	NOTARY_SUBMISSION="$(mktemp "$REPO_ROOT/build/release-gpui/notary-submission-XXXXXX.json")"
	SUBMISSION_ID="$(
		GHOSTEX_NOTARY_PROFILE="$NOTARY_PROFILE" \
			"$SCRIPT_DIR/macos-notary.sh" submit "$VERSION" "$DMG" "$NOTARY_SUBMISSION" | tail -n 1
	)"
	GHOSTEX_NOTARY_PROFILE="$NOTARY_PROFILE" \
		"$SCRIPT_DIR/macos-notary.sh" poll "$VERSION" "$DMG" "$SUBMISSION_ID"
	rm -f "$NOTARY_SUBMISSION"
}

phase_finalize() {
	if [[ "$MACOS_STAGE" == "build-sign" ]]; then
		printf 'GHOSTEX_MACOS_RELEASE_STAGE=build-sign ends at the DMG phase; skipping finalization.\n'
		exit 0
	fi
	[[ -f "$DMG" ]] || {
		echo "Notarized DMG is missing: $DMG (run --phase dmg and --phase notarize first)" >&2
		exit 1
	}
	if [[ "$UPDATE_SPARKLE" == "1" ]]; then
		APPCAST_WORK="$(mktemp -d "$REPO_ROOT/build/release-gpui/appcast-stage-XXXXXX")"
		cp "$REPO_ROOT/appcast.xml" "$APPCAST_WORK/appcast.xml"
		cp "$DMG" "$APPCAST_WORK/$(basename "$DMG")"
		VERSION="$VERSION" CHANGELOG_PATH="$REPO_ROOT/CHANGELOG.md" NOTES_PATH="$APPCAST_WORK/ghostex-$VERSION-arm64.md" node <<'JS'
const { readFileSync, writeFileSync } = require("node:fs");
const version = process.env.VERSION;
const changelog = readFileSync(process.env.CHANGELOG_PATH, "utf8");
const start = changelog.indexOf(`## ${version} -`);
if (start < 0) throw new Error(`CHANGELOG.md has no ${version} section`);
const next = changelog.indexOf("\n## ", start + 4);
const section = changelog.slice(start, next < 0 ? undefined : next).trim();
// CDXC:Release 2026-11-17 DECISION: the update window says where to go back (apps/desktop/src/app/window/update_available_modal.rs GO_BACK_LINE); on macOS that window is Sparkle's, so its notes end with the line.
const goBack = "If anything goes wrong after updating, you can go back to the version you have now in Settings › Updates, or download any older version from [GitHub](https://github.com/maddada/Ghostex/releases).";
writeFileSync(process.env.NOTES_PATH, `# Ghostex ${version}\n\n${section}\n\n${goBack}\n`);
JS

		GENERATE_ARGS=(
			--download-url-prefix "https://github.com/maddada/Ghostex/releases/download/v$VERSION/"
			--full-release-notes-url "https://github.com/maddada/Ghostex/releases/tag/v$VERSION"
			--embed-release-notes
			--maximum-versions 6
			-o "$APPCAST_WORK/appcast.xml"
		)
		if [[ -n "${SPARKLE_PRIVATE_KEY:-}" ]]; then
			printf '%s' "$SPARKLE_PRIVATE_KEY" | "$SPARKLE_ROOT/bin/generate_appcast" "${GENERATE_ARGS[@]}" --ed-key-file - "$APPCAST_WORK"
		else
			"$SPARKLE_ROOT/bin/generate_appcast" "${GENERATE_ARGS[@]}" "$APPCAST_WORK"
		fi
		cp "$APPCAST_WORK/appcast.xml" "$OUTPUT/appcast.xml"
		APPCAST_SIGNATURE="$(xmllint --xpath "string((//*[local-name()='item'][1]/*[local-name()='enclosure']/@*[local-name()='edSignature'])[1])" "$OUTPUT/appcast.xml")"
		if [[ -n "${SPARKLE_PRIVATE_KEY:-}" ]]; then
			printf '%s' "$SPARKLE_PRIVATE_KEY" | "$SPARKLE_ROOT/bin/sign_update" --ed-key-file - --verify "$DMG" "$APPCAST_SIGNATURE"
		else
			"$SPARKLE_ROOT/bin/sign_update" --verify "$DMG" "$APPCAST_SIGNATURE"
		fi
		[[ "$(xmllint --xpath "string((//*[local-name()='item'][1]/*[local-name()='version'])[1])" "$OUTPUT/appcast.xml")" == "$BUILD_NUMBER" ]]
		[[ "$(xmllint --xpath "string((//*[local-name()='item'][1]/*[local-name()='shortVersionString'])[1])" "$OUTPUT/appcast.xml")" == "$VERSION" ]]
		rm -rf "$APPCAST_WORK"
	fi

	ASSETS=("$DMG")
	MANIFEST_PATH="$APP_PATH/Contents/Resources/Web/on-demand-resources.json" \
		ASSET_PATH="$ON_DEMAND_ROOT" node <<'JS'
const { createHash } = require("node:crypto");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const manifest = JSON.parse(readFileSync(process.env.MANIFEST_PATH, "utf8"));
for (const asset of Object.values(manifest.assets ?? {})) {
  const file = join(process.env.ASSET_PATH, asset.name);
  const actual = createHash("sha256").update(readFileSync(file)).digest("hex");
  if (actual !== asset.sha256) throw new Error(`Sealed on-demand checksum mismatch for ${asset.name}`);
}
JS
	release_gpui_write_manifest "$OUTPUT" macos-arm64 "$VERSION" "${ASSETS[@]}"
	printf 'Built GPUI macOS release payload in %s\n' "$OUTPUT"
}

case "$PHASE" in
all)
	phase_prepare
	phase_stage_runtime
	phase_assemble
	phase_dmg
	phase_notarize
	phase_finalize
	;;
prepare) phase_prepare ;;
prepare-sources) phase_prepare_sources ;;
prepare-runtime) phase_prepare_runtime ;;
build-server) phase_build_server ;;
stage-runtime) phase_stage_runtime ;;
build-desktop) phase_build_desktop ;;
assemble) phase_assemble ;;
sign-app) phase_sign_app ;;
symbols) phase_symbols ;;
publish-components) phase_publish_components ;;
dmg) phase_dmg ;;
notarize) phase_notarize ;;
finalize) phase_finalize ;;
esac
