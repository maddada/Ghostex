#!/usr/bin/env bash
set -euo pipefail
# Trial only: puts another Ghostex.app into the finished installer and signs the result for this Mac only.
# trial-repack.sh <folder with the app's .dmg> <installer .dmg> <output folder>
[[ "${GITHUB_ACTIONS:-}" == true ]] || exit 1
WORK="$(mktemp -d)"
OUT="$3"
mkdir -p "$WORK/app" "$WORK/installer" "$WORK/stage" "$WORK/check" "$OUT"
APP_DMG="$(find "$1" -name 'ghostex-*-arm64.dmg' | head -1)"
[[ -n "$APP_DMG" ]] || { find "$1" -maxdepth 3; exit 1; }
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$WORK/app" "$APP_DMG"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$WORK/installer" "$2"
ditto "$WORK/app/Ghostex.app" "$WORK/Ghostex.app"
ditto "$WORK/installer/Install Ghostex.app" "$WORK/stage/Install Ghostex.app"
hdiutil detach -quiet "$WORK/app"
hdiutil detach -quiet "$WORK/installer"
(cd apps/mac-installer && cargo build --release --locked --target aarch64-apple-darwin --bin ghostex-mac-installer-pack)
TO="$WORK/stage/Install Ghostex.app/Contents"
UNPACKED="$(apps/mac-installer/target/aarch64-apple-darwin/release/ghostex-mac-installer-pack "$WORK/Ghostex.app" "$TO/Resources/Ghostex.tar.xz" | awk '$1 == "unpacked-bytes" { print $2 }')"
for KEY in CFBundleShortVersionString CFBundleVersion; do
	plutil -replace "$KEY" -string "$(plutil -extract "$KEY" raw "$WORK/Ghostex.app/Contents/Info.plist")" "$TO/Info.plist"
done
plutil -replace GhostexUnpackedBytes -string "$UNPACKED" "$TO/Info.plist"
codesign --force --sign - "$WORK/stage/Install Ghostex.app"
# Unpacks it as people's Macs will, and checks the developer's signature of the app.
"$TO/MacOS/Install Ghostex" --check "$WORK/check"
hdiutil create -quiet -srcfolder "$WORK/stage" -volname "Install Ghostex" -format UDZO "$OUT/installer.dmg"
PROGRAM="Contents/MacOS/Ghostex"
{
	echo "app: $(basename "$APP_DMG") $(shasum -a 256 "$APP_DMG" | cut -d' ' -f1)"
	echo "version: $(plutil -extract CFBundleShortVersionString raw "$WORK/Ghostex.app/Contents/Info.plist") ($(plutil -extract CFBundleVersion raw "$WORK/Ghostex.app/Contents/Info.plist"))"
	echo "program: $(shasum -a 256 "$WORK/Ghostex.app/$PROGRAM" | cut -d' ' -f1)"
	dwarfdump --uuid "$WORK/Ghostex.app/$PROGRAM"
	echo "AsyncDns in the program: $(grep -a -r -l AsyncDns "$WORK/Ghostex.app/Contents/MacOS" "$WORK/Ghostex.app/Contents/Resources" 2>/dev/null | sed "s|$WORK/||" | tr '\n' ' ')"
	codesign -dvv "$WORK/Ghostex.app" 2>&1 | grep -E 'Identifier|Authority=Developer|TeamIdentifier'
} | tee "$OUT/made-from.txt"
