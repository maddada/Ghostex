#!/usr/bin/env bash
# GhostexEditor, the window Ctrl+G opens: GhostexEditor.app on macOS, GhostexEditor.exe with its page
# in `web/` on Windows. Linux packages have none.
# Usage: prompt-editor.sh <platform> <folder to fill> <part version>
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
platform="$1"
stage="$2"
cd "$root"
case "$platform" in
darwin-arm64)
	GHOSTEX_EDITOR_ARCH=arm64 bash apps/editor/scripts/build-editor-app.sh
	ditto apps/editor/dist/GhostexEditor.app "$stage/GhostexEditor.app"
	;;
darwin-x64)
	GHOSTEX_EDITOR_ARCH=x86_64 bash apps/editor/scripts/build-editor-app.sh
	ditto apps/editor/dist/GhostexEditor.app "$stage/GhostexEditor.app"
	;;
windows-*)
	bash apps/editor/scripts/build-editor-desktop.sh
	cp -R apps/editor/dist/desktop/. "$stage/"
	;;
*)
	echo "The prompt editor is not built for $platform" >&2
	exit 2
	;;
esac
# The page is one file with its script and styles inside: a build that left the template's markers,
# or almost nothing, in it opens an empty window (tooling/validate-macos-app-bundle.mjs checks the
# bundled copy the same way).
page="$(find "$stage" -name index.html)"
if [[ "$(wc -c <"$page")" -lt 102400 ]] || grep -q "__GHOSTEX_EDITOR_\(BUNDLE\|STYLES\)__" "$page"; then
	echo "The prompt editor's page is not a finished build: $page" >&2
	exit 1
fi
