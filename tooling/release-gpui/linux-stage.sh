#!/usr/bin/env bash
set -euo pipefail

# Usage: linux-stage.sh [--phase all|build-desktop|stage] <version> [package-root]
#
# CDXC:Release 2026-12-27 WHY:
# Split into `build-desktop` (references + cargo build of ghostex-gpui and
# ghostex-gpui-cef-helper, reading no gxserver or code-server archives) and
# `stage` (the rest of staging). release-gpui-linux.yml runs `build-desktop`
# before awaiting the gxserver runtime artifact so the Linux desktop compile
# overlaps gxserver instead of sitting idle for 15-17 minutes (14.2.0 and
# 14.3.0). Without `--phase` (or with `--phase all`), both halves run in order
# exactly as before.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$SCRIPT_DIR/common.sh"
REPO_ROOT="$(release_gpui_repo_root)"
PHASE="all"
if [[ "${1:-}" == "--phase" ]]; then
	PHASE="${2:-}"
	[[ -n "$PHASE" ]] || {
		echo "Usage: linux-stage.sh [--phase all|build-desktop|stage] <version> [package-root]" >&2
		exit 2
	}
	shift 2
fi
case "$PHASE" in
all | build-desktop | stage) ;;
*)
	echo "Unknown Linux release phase: $PHASE (expected all, build-desktop, or stage)" >&2
	exit 2
	;;
esac
VERSION="${1:-}"
PACKAGE_ROOT="${2:-$REPO_ROOT/build/release-gpui/linux-package-root}"
release_gpui_require_version "$VERSION"
release_gpui_require_command bun
release_gpui_require_command cargo
# CI sets RUSTC_WRAPPER to kache (kache-action in release-gpui-linux.yml). cargo does not fall
# back when the wrapper is missing from PATH; it fails the compile after the
# sidebar bundle has already been built. Fail here instead, by name.
[[ -z "${RUSTC_WRAPPER:-}" ]] || release_gpui_require_command "$RUSTC_WRAPPER"

LINUX_ARCH="$(release_gpui_linux_arch)"
LINUX_ARCH_UPPER="$(printf '%s' "$LINUX_ARCH" | tr '[:lower:]' '[:upper:]')"

if [[ "$PHASE" == "all" || "$PHASE" == "build-desktop" ]]; then
	"$SCRIPT_DIR/prepare-references.sh"
fi

if [[ "$PHASE" == "build-desktop" ]]; then
	GHOSTEX_GPUI_MARKETING_VERSION="$VERSION" \
		GHOSTEX_CARGO_TIMINGS="${GHOSTEX_CARGO_TIMINGS:-0}" \
		"$REPO_ROOT/apps/desktop/scripts/build-linux-rust.sh"
	exit 0
fi

if [[ ! -x "$REPO_ROOT/build/remote-gxserver-linux/$LINUX_ARCH/package/bin/gxserver" ]]; then
	GHOSTEX_GPUI_MARKETING_VERSION="$VERSION" \
		"$REPO_ROOT/tooling/build-remote-gxserver-linux-release.sh" --arch "$LINUX_ARCH"
fi
CODE_SERVER_COMPONENT_VERSION="${GHOSTEX_CODE_SERVER_COMPONENT_VERSION:-$(node "$SCRIPT_DIR/code-server-component-identity.mjs" --root "$REPO_ROOT/.dependencies/code-server")}"
CODE_SERVER_ARCHIVE_ENV="GHOSTEX_ON_DEMAND_CODE_SERVER_LINUX_${LINUX_ARCH_UPPER}_ARCHIVE"
CODE_SERVER_ARCHIVE="${!CODE_SERVER_ARCHIVE_ENV:-$REPO_ROOT/build/runtime-artifacts/code-server-$LINUX_ARCH/code-server-$CODE_SERVER_COMPONENT_VERSION-linux-$LINUX_ARCH.tar.gz}"
[[ -f "$CODE_SERVER_ARCHIVE" && -f "$CODE_SERVER_ARCHIVE.sha256" ]] || {
	echo "Linux release packaging requires the verified Source component archive: $CODE_SERVER_ARCHIVE" >&2
	exit 1
}
export "$CODE_SERVER_ARCHIVE_ENV=$CODE_SERVER_ARCHIVE"
GHOSTEX_CODE_SERVER_COMPONENT_VERSION="$CODE_SERVER_COMPONENT_VERSION" \
GHOSTEX_ON_DEMAND_ASSETS=1 \
	GHOSTEX_GPUI_MARKETING_VERSION="$VERSION" \
	"$REPO_ROOT/apps/desktop/scripts/build-linux-app.sh"

APP_DIR="$REPO_ROOT/apps/desktop/build/linux/Ghostex"
[[ -x "$APP_DIR/ghostex-gpui-runtime" ]] || {
	echo "Linux build is missing its GPUI program" >&2
	exit 1
}
# CDXC:CefRuntime 2026-12-03 DECISION:
# User (Q5946): the separate setup program is gone; `Ghostex` is a link to the program, which
# starts without libcef.so and loads the downloaded Chromium itself (src/cef/linux_libcef_loader.rs).
[[ -L "$APP_DIR/Ghostex" && "$(readlink "$APP_DIR/Ghostex")" == "ghostex-gpui-runtime" ]] || {
	echo "Linux build's Ghostex must be a link to ghostex-gpui-runtime, not a separate setup program" >&2
	exit 1
}
# Each tool's output is read whole before it is searched: with pipefail, `grep -q` stopping early
# can end the tool with SIGPIPE and turn a match into a failure.
for program in ghostex-gpui-runtime ghostex-gpui-cef-helper; do
	dynamic_section="$(readelf -d "$APP_DIR/$program")" || {
		echo "Could not read the dynamic section of $program" >&2
		exit 1
	}
	if grep -q 'Shared library: \[libcef\.so\]' <<<"$dynamic_section"; then
		echo "Linux build's $program still links libcef.so at load time" >&2
		exit 1
	fi
done
# The GTK module guard (apps/desktop/native/linux/gtk_module_guard.c) only works while the program
# exports these two, ahead of libgobject and libgmodule in the global lookup order.
exported_symbols="$(nm -D --defined-only "$APP_DIR/ghostex-gpui-runtime")" || {
	echo "Could not read the exported symbols of ghostex-gpui-runtime" >&2
	exit 1
}
for symbol in g_object_set g_module_close; do
	grep -q " T $symbol\$" <<<"$exported_symbols" || {
		echo "Linux build's ghostex-gpui-runtime no longer exports $symbol (GTK module guard)" >&2
		exit 1
	}
done
[[ ! -e "$APP_DIR/libcef.so" ]] || {
	echo "Linux release build still bundles libcef.so" >&2
	exit 1
}
[[ -x "$APP_DIR/gxserver/bin/gxserver" ]] || {
	echo "Linux build is missing bundled gxserver" >&2
	exit 1
}
[[ -x "$APP_DIR/gxserver/bin/ghostex" ]] || {
	echo "Linux build is missing bundled ghostex CLI" >&2
	exit 1
}
release_gpui_report_repeated_data "$APP_DIR/ghostex-gpui-runtime"
release_gpui_report_repeated_data "$APP_DIR/gxserver/bin/gxserver"
# CDXC:RemoteScreen 2026-12-26 WHY: this step used to be skipped unless a variable no workflow set
# was on, so no Linux package through 13.6.0 could share its screen, and nothing noticed. The remote
# screen helper (its own GPL program) is a first-use part now: gxserver downloads the sealed one
# (server/src/first_use.rs), and packaging fails when a package neither carries nor seals it. It is
# not in the gxserver package: that one also goes to servers, which have no screen.
FIRST_USE_PARTS="$REPO_ROOT/tooling/first-use-parts/parts.mjs"
if ! node "$FIRST_USE_PARTS" left-out screen-helper "linux-$LINUX_ARCH"; then
	"$REPO_ROOT/tooling/build-screen-helper.sh" --static-libs --dest "$APP_DIR/gxserver/bin"
fi
node "$FIRST_USE_PARTS" check "linux-$LINUX_ARCH" "$APP_DIR/resources/on-demand-resources.json" \
	"screen-helper=$APP_DIR/gxserver/bin/ghostex-screen" \
	"code-grammars-common=$APP_DIR/resources/code-grammars-common/libghostex_code_grammars_common.so" \
	"diagrams-maths=$APP_DIR/resources/diagrams-maths/libghostex_diagrams_maths.so" \
	"sounds=$APP_DIR/resources/sounds/glass.mp3"
# CDXC:RemotePairing 2026-12-03 DECISION:
# User (Q5944, app-size page): "Linux packages: install the Easy Connect helper (tailcat) only when
# used?": "Do it". This reverses the 2026-11-02 approval of shipping it (~20 MB installed, ~7 MB of
# the download) for the desktop packages only: the gxserver package keeps it for remote computers
# and Cloud Boxes (server/package-remote-linux.mjs), and a desktop downloads the same prebuilt
# helper, sealed as the `tailcat` component, the first time Easy Connect needs it
# (server/src/tailcat/install.rs).
[[ ! -e "$APP_DIR/gxserver/bin/tailcat" ]] || {
	echo "Linux build still bundles tailcat in its gxserver package; it must be the sealed tailcat component" >&2
	exit 1
}
node -e '
const fs = require("node:fs");
const manifest = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
const component = manifest.components?.tailcat;
const asset = component?.platforms?.[`linux-${process.argv[2]}`];
if (!component?.componentVersion || component.downloadTag !== `tailcat-${component.componentVersion}` || !/^[0-9a-f]{64}$/.test(asset?.sha256 ?? "")) process.exit(1);
' "$APP_DIR/resources/on-demand-resources.json" "$LINUX_ARCH" || {
	echo "Linux build has no sealed tailcat component for linux-$LINUX_ARCH" >&2
	exit 1
}
[[ -f "$APP_DIR/gxserver/skills/ghostex/SKILL.md" ]] || {
	echo "Linux build is missing the bundled agent skills in its gxserver package (rebuild it with server/package-remote-linux.mjs)" >&2
	exit 1
}
for sound in arcade.mp3 copy.mp3; do
	[[ -f "$APP_DIR/resources/sounds/$sound" ]] || {
		echo "Linux build is missing the bundled sound resources/sounds/$sound" >&2
		exit 1
	}
done
# CDXC:Release 2026-11-14 SEE-ALSO:
# The CEF and Source component publishing lives in linux-publish-components.sh. A release that
# defers component signatures (GHOSTEX_COMPONENT_SIGNATURES_DEFERRED=1, CDXC:Release 2026-11-14 in
# publish-component.mjs) runs it as a step of its own that holds the signing key and builds nothing;
# everything else runs it here, in its old place.
if [[ "${GHOSTEX_COMPONENT_SIGNATURES_DEFERRED:-0}" != "1" ]]; then
	"$SCRIPT_DIR/linux-publish-components.sh" "$CODE_SERVER_COMPONENT_VERSION" "$CODE_SERVER_ARCHIVE"
fi

rm -rf "$PACKAGE_ROOT"
mkdir -p \
	"$PACKAGE_ROOT/opt/ghostex" \
	"$PACKAGE_ROOT/usr/bin" \
	"$PACKAGE_ROOT/usr/share/applications" \
	"$PACKAGE_ROOT/usr/share/icons/hicolor/256x256/apps"
cp -a "$APP_DIR/." "$PACKAGE_ROOT/opt/ghostex/"
cp "$REPO_ROOT/apps/desktop/resources/AppIcon.appiconset/icon_256x256.png" \
	"$PACKAGE_ROOT/usr/share/icons/hicolor/256x256/apps/ghostex.png"
# CDXC:Cli 2026-10-26 SEE-ALSO:
# The desktop app recognises this script as Ghostex's own CLI only byte for
# byte (GPUI_LINUX_PACKAGE_CLI_WRAPPER in
# apps/desktop/src/app/helpers/os_cli/cli_install.rs); change both together.
cat >"$PACKAGE_ROOT/usr/bin/ghostex" <<'EOF'
#!/usr/bin/env bash
exec /opt/ghostex/gxserver/bin/ghostex "$@"
EOF
chmod 755 "$PACKAGE_ROOT/usr/bin/ghostex"
ln -s ghostex "$PACKAGE_ROOT/usr/bin/gx"
cat >"$PACKAGE_ROOT/usr/share/applications/ghostex.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Ghostex
Comment=AI development workspaces and terminals
Exec=/usr/bin/ghostex %U
Icon=ghostex
Terminal=false
Categories=Development;TerminalEmulator;
StartupNotify=true
StartupWMClass=ghostex
MimeType=x-scheme-handler/ghostex;
EOF

printf 'Staged Linux %s package root in %s\n' "$LINUX_ARCH" "$PACKAGE_ROOT"
