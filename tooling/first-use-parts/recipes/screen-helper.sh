#!/usr/bin/env bash
# The remote screen helper as a first-use part: `ghostex-screen` with its licence texts and the
# versions in it, on macOS inside GhostexScreen.app.
# Usage: screen-helper.sh <platform> <folder to fill> <part version>
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
platform="$1"
stage="$2"
version="$3"
case "$platform" in
darwin-arm64)
	built="$root/build/first-use-parts/screen-helper-$platform"
	"$root/tooling/build-screen-helper.sh" --target aarch64-apple-darwin --dest "$built"
	"$root/apps/desktop/scripts/package-macos-gxserver-bundles.sh" --screen-only "$stage" "$built/ghostex-screen" "$(cut -d- -f1,2 <<<"$version" | tr - .)"
	;;
darwin-x64)
	built="$root/build/first-use-parts/screen-helper-$platform"
	"$root/tooling/build-screen-helper.sh" --target x86_64-apple-darwin --dest "$built"
	"$root/apps/desktop/scripts/package-macos-gxserver-bundles.sh" --screen-only "$stage" "$built/ghostex-screen" "$(cut -d- -f1,2 <<<"$version" | tr - .)"
	;;
linux-*)
	# Nothing but the C library is loaded: it runs on every distribution (CDXC:RemoteScreen 2026-12-17
	# in tooling/build-screen-helper.sh).
	"$root/tooling/build-screen-helper.sh" --static-libs --dest "$stage"
	;;
windows-*)
	pwsh -NoProfile -File "$root/tooling/build-screen-helper.ps1" -Arch "${platform#windows-}" -DestDir "$(cygpath -w "$stage")"
	;;
*)
	echo "The screen helper is not built for $platform" >&2
	exit 2
	;;
esac
