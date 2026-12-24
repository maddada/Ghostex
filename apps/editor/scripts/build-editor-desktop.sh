#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$ROOT"

bun apps/editor/scripts/build-editor-web.mjs
# From inside its folder, so cargo uses the Rust version pinned there.
(cd apps/editor/desktop && cargo build --release)

DIST="$ROOT/apps/editor/dist/desktop"
mkdir -p "$DIST"

case "$(uname -s)" in
MINGW* | MSYS* | CYGWIN*)
	cp "$ROOT/apps/editor/desktop/target/release/ghostex-editor.exe" "$DIST/GhostexEditor.exe"
	;;
*)
	cp "$ROOT/apps/editor/desktop/target/release/ghostex-editor" "$DIST/ghostex-editor"
	;;
esac

rm -rf "$DIST/web"
mkdir -p "$DIST/web"
cp -R "$ROOT/apps/editor/dist/web/." "$DIST/web/"
