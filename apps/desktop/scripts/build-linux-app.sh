#!/usr/bin/env bash
# CDXC:PlatformSupport 2026-07-04:
# Linux packaging skeleton for the GPUI app, mirroring the shape of
# build-windows-app.ps1: build the sidebar bundle, build both Rust binaries,
# then stage a flat CEF-conventional layout.
# CDXC:PlatformSupport 2026-07-05: device-verified on Ubuntu 26.04 —
# builds, stages, and the staged app launches with working CEF sidebar and
# local gxserver. Deliberately not yet covered here (macOS-script parity
# items to port as Linux support matures): CLI resources, updater
# integration, signing,
# desktop-entry/icon install, and package formats (deb/rpm/AppImage/flatpak).
# Source is an on-demand code-server component in relocatable packages. Dev
# builds resolve a built repository checkout through the baked
# CARGO_MANIFEST_DIR candidate, and otherwise install the published component
# matching the checkout from the manifest staged in step 4.
#
# Development layouts keep CEF beside the executable. Release layouts stage the
# runtime without CEF (`Ghostex` is a link to it); the runtime loads libcef.so
# from the installed component when CEF starts (src/cef/linux_libcef_loader.rs).
#   build/linux/Ghostex/
#     Ghostex
#     ghostex-gpui-cef-helper          <- cef/linux_x11.rs sets this as
#                                         browser_subprocess_path (sibling)
#     libcef.so, libEGL.so, ...        <- CEF Release/ payload
#     icudtl.dat, *.pak, *.bin,
#     locales/                         <- CEF Resources/ payload
#     dist/sidebar/                    <- the CEF page bundles; the
#                                         /dist/sidebar/ path segment is
#                                         load-bearing for the CEF helper's
#                                         first-party URL check.
#     resources/sounds/                <- completion and copy sounds
#                                         (gpui_completion_sound_path)
#     resources/THIRD_PARTY_NOTICES.md <- third-party licence notices
#
# Runtime notes:
# - The app forces X11 app-wide (XWayland on Wayland desktops) and appends
#   --ozone-platform=x11 to Chromium itself (cef/linux_x11.rs); no launcher
#   flags are needed.
# - CEF's SUID chrome-sandbox binary is intentionally not staged: the app
#   initializes CEF with no_sandbox, matching the macOS/Windows builds.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GPUI_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$GPUI_DIR/../.." && pwd)"
APP_NAME="Ghostex"
APP_DIR="$GPUI_DIR/build/linux/$APP_NAME"
ON_DEMAND_COMPONENTS="${GHOSTEX_ON_DEMAND_ASSETS:-0}"
RELEASE_VERSION="${GHOSTEX_GPUI_MARKETING_VERSION:-$(node -p "require('$REPO_ROOT/package.json').version")}"
CARGO_OUTPUT_ROOT="${CARGO_TARGET_DIR:-$GPUI_DIR/target}"
if [[ "$CARGO_OUTPUT_ROOT" != /* ]]; then
	CARGO_OUTPUT_ROOT="$GPUI_DIR/$CARGO_OUTPUT_ROOT"
fi

# Same CEF cache location contract as build-macos-app.sh / the Windows
# script: cef-dll-sys's build script downloads the CEF binary distribution
# into CEF_PATH. Honor an explicit location so WSL builds can keep the CEF
# archive on the Linux filesystem, where unpacking can preserve timestamps.
export CEF_PATH="${CEF_PATH:-$GPUI_DIR/build/cef-cache}"
# shellcheck source=cef-distribution.sh
source "$SCRIPT_DIR/cef-distribution.sh"
ghostex_prepare_versioned_cef_path "$CEF_PATH" >/dev/null
CEF_RUST_TARGET="$(uname -m)-unknown-linux-gnu"

# 1) Sidebar bundle (same steps as the macOS script).
(
	cd "$REPO_ROOT"
	bunx tailwindcss -i packages/core-ui/styles/shadcn.css -o packages/core-ui/styles/shadcn.generated.css --minify
	bunx vite build --config "$GPUI_DIR/vite.config.ts"
)

# 2) Rust binaries (main app + CEF helper). Requires cmake and ninja
# (cef-dll-sys builds libcef_dll_wrapper), plus Zig 0.17.x for
# libghostty-vt (GHOSTEX_ZIG override honored by apps/desktop/build.rs).
# A local start builds them with build-linux-rust.sh (dev settings), usually
# in the background before this script runs (GHOSTEX_GPUI_USE_PREBUILT_RUST=1);
# release packaging builds them below with release-size.toml.
build_release_rust() (
	# The component signing key (release workflows set it on the steps that publish components)
	# never reaches cargo, build scripts or the compiler wrapper; the component publishing below still has it.
	unset GHOSTEX_COMPONENT_SIGNING_KEY
	cd "$GPUI_DIR"
	cargo build --release --bins --config release-size.toml
)
if [[ "${GHOSTEX_GPUI_USE_PREBUILT_RUST:-0}" == "1" ]]; then
	echo "Using the Rust binaries cargo xtask start built alongside gxserver."
elif [[ "${GHOSTEX_LOCAL_START:-0}" == "1" ]]; then
	"$SCRIPT_DIR/build-linux-rust.sh"
else
	build_release_rust
fi

# 3) Locate the extracted CEF distribution. Unlike the macOS bundle layout,
# download-cef extracts the Linux minimal distribution FLAT (verified on
# device 2026-07-05): binaries, .pak/.dat/.bin resources, and locales/ all
# sit directly in $CEF_PATH/<cef-version>/cef_linux_<arch>/ with no Release/
# or Resources/ subdirectories, alongside SDK-only build support
# (CMakeLists.txt, cmake/, include/, libcef_dll/, archive.json).
CEF_PAYLOAD="$(ghostex_cef_distribution_dir "$CEF_PATH" "$CEF_RUST_TARGET")"
if [[ ! -f "$CEF_PAYLOAD/libcef.so" ]]; then
	echo "cef-rs did not produce libcef.so under $CEF_PAYLOAD" >&2
	exit 1
fi
if [[ ! -f "$CEF_PAYLOAD/icudtl.dat" ]]; then
	echo "CEF payload directory $CEF_PAYLOAD is missing icudtl.dat" >&2
	exit 1
fi

CEF_COMPONENT_VERSION="$(sed -n 's/^#define CEF_VERSION "\([^"]*\)"$/\1/p' "$CEF_PAYLOAD/include/cef_version.h" | head -n 1 | sed 's/[^A-Za-z0-9._-]/-/g')"
if [[ -z "$CEF_COMPONENT_VERSION" ]]; then
	echo "Could not resolve the CEF component version from $CEF_PAYLOAD/include/cef_version.h" >&2
	exit 1
fi
# The stripped Linux archive (strip_cef_component_elf_files) has its own
# component identity; apps/desktop/build.rs appends the same suffix to the
# version the app accepts. SEE-ALSO: LINUX_CEF_COMPONENT_SUFFIX in build.rs.
LINUX_CEF_COMPONENT_SUFFIX="-stripped"
CEF_COMPONENT_VERSION="$CEF_COMPONENT_VERSION$LINUX_CEF_COMPONENT_SUFFIX"
CEF_COMPONENT_ARCH="x64"
if [[ "$(uname -m)" == "aarch64" ]]; then
	CEF_COMPONENT_ARCH="arm64"
fi

# CDXC:Release 2026-10-22 WHY:
# The CEF Linux distribution ships libcef.so unstripped: 1.45 GB on x64 and
# 2.49 GB on arm64, most of it debug sections and the static symbol table,
# which nothing reads at runtime. Stripping them (the dynamic symbols stay)
# takes the first-launch download from 366 MB to 152 MB on x64 and from 493 MB
# to 155 MB on arm64, and the installed runtime from 1.5 GB (2.6 GB on arm64)
# to under 400 MB. Each architecture builds natively, so the host's binutils
# strip reads every file.
strip_cef_component_elf_files() {
	local root="$1" file
	command -v strip >/dev/null 2>&1 || {
		echo "binutils strip is required to strip the Linux CEF component" >&2
		exit 1
	}
	while IFS= read -r -d '' file; do
		[[ "$(head -c 4 "$file" | od -An -tx1 | tr -d ' \n')" == "7f454c46" ]] || continue
		strip --strip-unneeded "$file"
	done < <(find "$root" -type f -print0)
}

prepare_cef_component() {
	local component_root asset_dir component_manifest stage_root archive_path build_manifest
	local code_server_archive code_server_archive_env code_server_component_version code_server_asset_dir expected_code_server_archive
	component_root="${GHOSTEX_ON_DEMAND_COMPONENT_ROOT:-$REPO_ROOT/build/on-demand-components}"
	asset_dir="${GHOSTEX_ON_DEMAND_COMPONENT_ASSET_DIR:-$component_root/assets}"
	component_manifest="${GHOSTEX_ON_DEMAND_COMPONENTS_MANIFEST:-$component_root/components.json}"
	stage_root="$(mktemp -d "$GPUI_DIR/build/cef-linux-component-XXXXXX")"
	archive_path="$asset_dir/$(node "$REPO_ROOT/tooling/release-gpui/component-archive-name.mjs" \
		cef "$CEF_COMPONENT_VERSION" "linux-$CEF_COMPONENT_ARCH")"
	mkdir -p "$asset_dir"
	printf '{"components":{}}\n' >"$component_manifest"
	cp -R "$CEF_PAYLOAD/." "$stage_root/"
	rm -rf "$stage_root/CMakeLists.txt" "$stage_root/cmake" "$stage_root/include" \
		"$stage_root/libcef_dll" "$stage_root/archive.json"
	rm -f "$stage_root/chrome-sandbox"
	strip_cef_component_elf_files "$stage_root"
	"$REPO_ROOT/tooling/release-gpui/create-deterministic-tar.sh" "$stage_root" "$archive_path"
	rm -rf "$stage_root"
	node "$REPO_ROOT/tooling/release-gpui/publish-component.mjs" \
		--metadata-only \
		--component cef \
		--version "$CEF_COMPONENT_VERSION" \
		--asset-dir "$asset_dir" \
		--output "$component_manifest"
	code_server_archive_env="GHOSTEX_ON_DEMAND_CODE_SERVER_LINUX_$(printf '%s' "$CEF_COMPONENT_ARCH" | tr '[:lower:]' '[:upper:]')_ARCHIVE"
	code_server_archive="${!code_server_archive_env:-}"
	if [[ -n "$code_server_archive" ]]; then
		code_server_component_version="${GHOSTEX_CODE_SERVER_COMPONENT_VERSION:-}"
		[[ -n "$code_server_component_version" ]] || {
			echo "GHOSTEX_CODE_SERVER_COMPONENT_VERSION is required with the Linux Source component archive" >&2
			exit 1
		}
		expected_code_server_archive="code-server-$code_server_component_version-linux-$CEF_COMPONENT_ARCH.tar.gz"
		[[ "$(basename "$code_server_archive")" == "$expected_code_server_archive" ]] || {
			echo "Linux Source component identity mismatch: expected $expected_code_server_archive" >&2
			exit 1
		}
		[[ -f "$code_server_archive" && -f "$code_server_archive.sha256" ]] || {
			echo "Linux Source component archive or checksum sidecar is missing: $code_server_archive" >&2
			exit 1
		}
		node "$REPO_ROOT/tooling/release-gpui/verify-code-server-archive.mjs" \
			--archive "$code_server_archive" \
			--version "$code_server_component_version" \
			--platform "linux-$CEF_COMPONENT_ARCH"
		code_server_asset_dir="$(dirname "$code_server_archive")"
		node "$REPO_ROOT/tooling/release-gpui/publish-component.mjs" \
			--metadata-only \
			--require-sha256-sidecars \
			--component code-server \
			--version "$code_server_component_version" \
			--asset-dir "$code_server_asset_dir" \
			--output "$component_manifest"
	fi
	build_manifest="$component_root/linux-$CEF_COMPONENT_ARCH-assets.json"
	node -e 'const fs=require("node:fs");fs.writeFileSync(process.argv[1],JSON.stringify({assets:[],version:process.argv[2]},null,2)+"\n")' \
		"$build_manifest" "$RELEASE_VERSION"
	mkdir -p "$APP_DIR/resources"
	# Collab, the sharing extension gxserver downloads when the owner installs it (server/src/collab_shim/install.rs); release builds only.
	"$REPO_ROOT/tooling/collab/seal-component.sh" "linux-$CEF_COMPONENT_ARCH" "$component_manifest"
	# The Storage extension's disk scanner, downloaded when the owner installs Storage (server/src/storage_extension/install.rs); release builds only.
	"$REPO_ROOT/tooling/storage/seal-component.sh" "linux-$CEF_COMPONENT_ARCH" "$component_manifest"
	# The language files gxserver downloads when the Language setting picks one (server/src/languages.rs); release builds only.
	"$REPO_ROOT/tooling/i18n/seal-languages.sh" "$component_manifest"
	# The grammars of the ten heaviest languages, downloaded on first use (apps/desktop/src/app/native_docs/code_grammars.rs); release builds only.
	"$REPO_ROOT/tooling/code-grammars/seal-component.sh" "linux-$CEF_COMPONENT_ARCH" "$component_manifest"
	# The parts that download on first use (packages/first-use/parts.json); release builds only.
	node "$REPO_ROOT/tooling/first-use-parts/parts.mjs" seal "linux-$CEF_COMPONENT_ARCH" "$component_manifest"
	# The Easy Connect helper, which this package leaves out and gxserver downloads the first time
	# Easy Connect needs it (CDXC:RemotePairing 2026-12-03 in server/src/tailcat/install.rs). It is
	# the gxserver package's own prebuilt tailcat; linux-publish-components.sh publishes it.
	local tailcat_component_version
	tailcat_component_version="$("$REPO_ROOT/tooling/tailcat/build-component.sh" \
		--platform "linux-$CEF_COMPONENT_ARCH" \
		--binary "$REPO_ROOT/build/remote-gxserver-linux/$CEF_COMPONENT_ARCH/package/bin/tailcat" \
		--out "$asset_dir")"
	node "$REPO_ROOT/tooling/release-gpui/publish-component.mjs" \
		--metadata-only \
		--component tailcat \
		--version "$tailcat_component_version" \
		--asset-dir "$asset_dir" \
		--output "$component_manifest"
	node "$REPO_ROOT/tooling/release-gpui/on-demand-manifest.mjs" seal \
		--build-manifest "$build_manifest" \
		--component-manifest "$component_manifest" \
		--output "$APP_DIR/resources/on-demand-resources.json" \
		--repo maddada/Ghostex
}

# 4) Stage the app directory.
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR"

if [[ "$ON_DEMAND_COMPONENTS" == "1" ]]; then
	# CDXC:CefRuntime 2026-12-03 DECISION:
	# User (Q5946): no separate setup program; the main program opens without Chromium and loads
	# it from the installed component when it starts CEF (src/cef/linux_libcef_loader.rs). `Ghostex` stays the name
	# the desktop entry, AppRun, the CLI and older updaters start, as a link to the program, so the
	# running process is still `ghostex-gpui-runtime` to everything that looks for it.
	cp "$CARGO_OUTPUT_ROOT/release/ghostex-gpui" "$APP_DIR/ghostex-gpui-runtime"
	ln -s ghostex-gpui-runtime "$APP_DIR/Ghostex"
	# The app refuses a sealed CEF component whose version differs from the one
	# build.rs compiled in, which no release job would notice before users.
	grep -a -q -F -- "$CEF_COMPONENT_VERSION" "$APP_DIR/ghostex-gpui-runtime" || {
		echo "The app does not expect CEF component $CEF_COMPONENT_VERSION; apps/desktop/build.rs and this script disagree on LINUX_CEF_COMPONENT_SUFFIX" >&2
		exit 1
	}
else
	cp "$CARGO_OUTPUT_ROOT/release/ghostex-gpui" "$APP_DIR/Ghostex"
fi
cp "$CARGO_OUTPUT_ROOT/release/ghostex-gpui-cef-helper" "$APP_DIR/"
if [[ "$ON_DEMAND_COMPONENTS" == "1" ]]; then
	prepare_cef_component
else
	cp -R "$CEF_PAYLOAD/." "$APP_DIR/"
	# SDK build-support files are not runtime payload.
	rm -rf "$APP_DIR/CMakeLists.txt" "$APP_DIR/cmake" "$APP_DIR/include" \
		"$APP_DIR/libcef_dll" "$APP_DIR/archive.json"
	# no_sandbox runtime: the SUID sandbox helper stays out of the layout.
	rm -f "$APP_DIR/chrome-sandbox"
	# The Code view installs the published code-server component that matches
	# the checkout (tooling/release-gpui/linux-dev-code-server-manifest.mjs).
	if ! node "$REPO_ROOT/tooling/release-gpui/linux-dev-code-server-manifest.mjs" \
		--code-server-root "$REPO_ROOT/.dependencies/code-server" \
		--platform "linux-$CEF_COMPONENT_ARCH" \
		--version "$RELEASE_VERSION" \
		--cache-dir "$REPO_ROOT/build/on-demand-components/linux-dev" \
		--output "$APP_DIR/resources/on-demand-resources.json"; then
		echo "warning: no published code-server component matches .dependencies/code-server; the Code view will be unavailable in this build" >&2
	fi
	# The released Storage scanner a local build installs (CDXC:Storage 2026-12-19 in
	# server/src/components/mod.rs `released_manifest_path`).
	mkdir -p "$APP_DIR/resources"
	cp "$REPO_ROOT/tooling/collab/released-components.json" "$APP_DIR/resources/released-components.json"
	# A release downloads the code-grammars component the first time it is needed; a local build
	# has no sealed record for it, so it carries the library (CDXC:Highlighting 2026-12-03 in
	# apps/desktop/src/app/native_docs/code_grammars.rs). GHOSTEX_LOCAL_CODE_GRAMMARS=0 leaves it out.
	if [[ "${GHOSTEX_LOCAL_CODE_GRAMMARS:-1}" == "1" ]]; then
		"$REPO_ROOT/tooling/code-grammars/build-component.sh" --platform "linux-$CEF_COMPONENT_ARCH" \
			--stage-only "$APP_DIR/resources/code-grammars" >/dev/null
	fi
	# A local build carries its own copy of every language file, since it has no sealed record to
	# download one from (CDXC:Languages 2026-12-03 in build-macos-app.sh). GHOSTEX_LOCAL_LANGUAGE_FILES=0 leaves it out.
	if [[ "${GHOSTEX_LOCAL_LANGUAGE_FILES:-1}" == "1" ]]; then
		node "$REPO_ROOT/tooling/i18n/build-language-files.mjs" --files-only --out "$APP_DIR/resources/languages" >/dev/null
		rm -f "$APP_DIR/resources/languages/languages.json"
	fi
fi
mkdir -p "$APP_DIR/dist"
cp -R "$GPUI_DIR/dist/sidebar" "$APP_DIR/dist/sidebar"
# Completion and copy sounds, played from resources/sounds beside the
# executable. Keep in step with build-windows-app.ps1, build-windows-app-wsl.sh
# and the macOS asset list in build-macos-app.sh.
mkdir -p "$APP_DIR/resources/sounds"
node "$REPO_ROOT/tooling/first-use-parts/sounds.mjs" app "linux-$CEF_COMPONENT_ARCH" "$APP_DIR/resources/sounds"
# The code-colouring languages the app used to build in: a release downloads them the first time one
# is needed (packages/first-use/parts.json), any other build carries the library.
rm -rf "$APP_DIR/resources/code-grammars-common"
if [[ "${GHOSTEX_LOCAL_CODE_GRAMMARS:-1}" == "1" ]] &&
	! node "$REPO_ROOT/tooling/first-use-parts/parts.mjs" left-out code-grammars-common "linux-$CEF_COMPONENT_ARCH"; then
	mkdir -p "$APP_DIR/resources/code-grammars-common"
	"$REPO_ROOT/tooling/first-use-parts/recipes/code-grammars-common.sh" "linux-$CEF_COMPONENT_ARCH" \
		"$APP_DIR/resources/code-grammars-common" local >&2
fi
# What draws Mermaid diagrams and maths formulas, the same way.
rm -rf "$APP_DIR/resources/diagrams-maths"
if ! node "$REPO_ROOT/tooling/first-use-parts/parts.mjs" left-out diagrams-maths "linux-$CEF_COMPONENT_ARCH"; then
	mkdir -p "$APP_DIR/resources/diagrams-maths"
	"$REPO_ROOT/tooling/first-use-parts/recipes/diagrams-maths.sh" "linux-$CEF_COMPONENT_ARCH" \
		"$APP_DIR/resources/diagrams-maths" local >&2
fi
# The licence notices of the bundled third-party parts (the theme preset palettes among them).
cp "$REPO_ROOT/THIRD_PARTY_NOTICES.md" "$APP_DIR/resources/"

# 5) Bundle the local gxserver package (bin/gxserver + zmx + node runtime),
# produced by server/package-remote-linux.mjs. The GPUI app resolves it
# at <executable dir>/gxserver/bin/gxserver in this flat layout
# (gpui_resolve_local_gxserver_binary), matching macOS's bundled
# Contents/Resources/Web/gxserver.
GXSERVER_ARCH="x64"
if [[ "$(uname -m)" == "aarch64" ]]; then
	GXSERVER_ARCH="arm64"
fi
GXSERVER_PACKAGE="$REPO_ROOT/build/remote-gxserver-linux/$GXSERVER_ARCH/package"
if [[ ! -x "$GXSERVER_PACKAGE/bin/gxserver" ]]; then
	echo "gxserver package not found at $GXSERVER_PACKAGE." >&2
	echo "Build it first: bun server/package-remote-linux.mjs --arch $GXSERVER_ARCH" >&2
	exit 1
fi
cp -R "$GXSERVER_PACKAGE" "$APP_DIR/gxserver"
# A release package leaves the Easy Connect helper out; it is the sealed `tailcat` component
# (prepare_cef_component). Local starts keep it.
if [[ "$ON_DEMAND_COMPONENTS" == "1" ]]; then
	rm -f "$APP_DIR/gxserver/bin/tailcat"
fi

echo "Staged $APP_DIR"
