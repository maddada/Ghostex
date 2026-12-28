#!/usr/bin/env bash
set -euo pipefail

# Lays out a macOS gxserver package's programs as two minimal app bundles:
#
#   <package>/GhostexServer.app/Contents/MacOS/gxserver   (com.madda.ghostex.gxserver)
#   <package>/GhostexSessions.app/Contents/MacOS/zmx      (com.madda.ghostex.zmx)
#   <package>/bin/gxserver -> ../GhostexServer.app/Contents/MacOS/gxserver
#   <package>/bin/zmx      -> ../GhostexSessions.app/Contents/MacOS/zmx
#   <package>/bin/ghostex  -> gxserver
#   <package>/GhostexTray.app/Contents/MacOS/ghostex-tray (com.madda.ghostex.tray, when given)
#   <package>/GhostexScreen.app/Contents/MacOS/ghostex-screen (com.madda.ghostex.screen, when given)
#
# Usage: package-macos-gxserver-bundles.sh <package-dir> <gxserver-binary> <zmx-binary> <version> [<tray-helper-binary>] [<screen-helper-binary>]
#        package-macos-gxserver-bundles.sh --screen-only <folder> <screen-helper-binary> <version>
#        (GhostexScreen.app alone, for the release's first-use part: tooling/first-use-parts/recipes/screen-helper.sh)
#
# CDXC:RemoteScreen 2026-12-16 WHY: the remote screen helper (apps/screen-helper, GPL, its own
# program) shipped in no macOS build, so Remote screen said "the screen helper is missing" on every
# DMG, Homebrew and updated install (#1702). It is a bundle of its own for the same reason as the
# others: macOS remembers its Screen Recording and Accessibility grants by bundle identifier and
# Developer ID, so they survive updates. Its licence texts sit in its Contents/Resources. gxserver
# finds it from the package's bin/ (helper_binary in server/src/remote_screen/helper.rs).
#
# CDXC:Tray 2026-12-06 WHY: the tray helper (apps/tray-helper) is a bundle of its own with
# LSUIElement, so macOS shows its menu bar item without a Dock icon or an app menu; gxserver starts
# it from beside the package's bin/ (helper_binary in server/src/tray/supervisor.rs). It has no bin/
# link: nothing runs it but gxserver.
#
# CDXC:RemotePairing 2026-11-04 WHY: macOS remembers a program that is not inside an app by its
# file and signature, and Local Network privacy also uses the program's build UUID (TN3179), so a
# Mac running gxserver without the Ghostex app (a remote Mac mini) asked for its permissions again
# after every Ghostex update and filled Privacy & Security with duplicate gxserver and zmx rows
# (Discord, randomsand). A program that is an app's main executable is remembered by the app's
# bundle identifier and Developer ID signature, which every build keeps. Each program is the main
# executable of its own bundle because a second program in Contents/MacOS is still identified as a
# loose tool (checked with `codesign -dv <pid>`: a bundle's helper reports "Info.plist=not bound").
# The bin/ links keep every caller's path (launchd jobs, the CLI, zmx session supervisors, remote
# setup), and a program started through a link is still identified as its bundle. The executables
# keep their names, so process lists and `pgrep zmx` read as before. A bundle that touches a
# protected resource without a usage string is ended by macOS, and anything run in a terminal
# session may reach any of them, so both carry the same set a terminal app declares.
# SEE-ALSO: sign_gxserver_bundles in codesign-gpui-app.sh, `sign_package` in
# tooling/xtask/src/start_server.rs, `remove_leftover_releases` in server/src/setup.rs.
#
# CDXC:HelperNames 2026-11-21 WHY: both bundles carry the Ghostex icon (Contents/Resources/AppIcon.icns,
# up to 256 px from the app's own icon set), so a privacy prompt or a Privacy & Security row for
# "Ghostex Server" or "Ghostex Sessions" shows Ghostex's icon instead of a blank app. People hesitated
# to approve a helper they could not tie to Ghostex. The icon and the name are not part of the
# signature's designated requirement (bundle id + Team ID), so existing approvals carry over.

SCREEN_ONLY=0
if [[ "${1:-}" == "--screen-only" && "$#" == 4 ]]; then
	SCREEN_ONLY=1
	set -- "$2" "" "" "$4" "" "$3"
fi
if [[ "$#" -lt 4 || "$#" -gt 6 ]]; then
	echo "Usage: $0 <package-dir> <gxserver-binary> <zmx-binary> <version> [<tray-helper-binary>] [<screen-helper-binary>]" >&2
	exit 2
fi
PACKAGE_DIR="$1"
GXSERVER_BINARY="$2"
ZMX_BINARY="$3"
VERSION="$4"
TRAY_BINARY="${5:-}"
SCREEN_BINARY="${6:-}"

GXSERVER_BUNDLE="GhostexServer.app"
ZMX_BUNDLE="GhostexSessions.app"
TRAY_BUNDLE="GhostexTray.app"
SCREEN_BUNDLE="GhostexScreen.app"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_ICON_SOURCE_SET="$SCRIPT_DIR/../resources/AppIcon.appiconset"
ICNS_WRITER="$SCRIPT_DIR/write-macos-icns.py"

xml_escape() {
	local value="$1"
	value="${value//&/&amp;}"
	value="${value//</&lt;}"
	value="${value//>/&gt;}"
	printf '%s' "$value"
}

# Prints the usage strings, one <key>/<string> pair per line, for a bundle named $1.
usage_descriptions() {
	local who="$1" key text
	while IFS='|' read -r key text; do
		printf '\t<key>%s</key>\n\t<string>%s</string>\n' "$key" "$(xml_escape "${text//@WHO@/$who}")"
	done <<'EOF_USAGE'
NSLocalNetworkUsageDescription|@WHO@ or a program running in a Ghostex session would like to reach devices on your local network.
NSDocumentsFolderUsageDescription|@WHO@ or a program running in a Ghostex session would like to access your Documents folder.
NSDesktopFolderUsageDescription|@WHO@ or a program running in a Ghostex session would like to access your Desktop folder.
NSDownloadsFolderUsageDescription|@WHO@ or a program running in a Ghostex session would like to access your Downloads folder.
NSNetworkVolumesUsageDescription|@WHO@ or a program running in a Ghostex session would like to access files on a network volume.
NSRemovableVolumesUsageDescription|@WHO@ or a program running in a Ghostex session would like to access files on a removable volume.
NSFileProviderDomainUsageDescription|@WHO@ or a program running in a Ghostex session would like to access files managed by a cloud storage app.
NSAppleEventsUsageDescription|@WHO@ or a program running in a Ghostex session would like to use AppleScript.
NSSystemAdministrationUsageDescription|@WHO@ or a program running in a Ghostex session requires elevated privileges.
NSMicrophoneUsageDescription|A program running in a Ghostex session would like to use your microphone.
NSCameraUsageDescription|A program running in a Ghostex session would like to use the camera.
NSAudioCaptureUsageDescription|A program running in a Ghostex session would like to access your system's audio.
NSBluetoothAlwaysUsageDescription|A program running in a Ghostex session would like to use Bluetooth.
NSSpeechRecognitionUsageDescription|A program running in a Ghostex session would like to use speech recognition.
NSContactsUsageDescription|A program running in a Ghostex session would like to access your Contacts.
NSCalendarsUsageDescription|A program running in a Ghostex session would like to access your Calendar.
NSRemindersUsageDescription|A program running in a Ghostex session would like to access your reminders.
NSPhotoLibraryUsageDescription|A program running in a Ghostex session would like to access your Photo Library.
NSLocationUsageDescription|A program running in a Ghostex session would like to access your location.
NSMotionUsageDescription|A program running in a Ghostex session would like to access motion data.
EOF_USAGE
}

# write_bundle <bundle-dir-name> <executable-name> <source-binary> <bundle-id> <display-name>
write_bundle() {
	local bundle_dir="$PACKAGE_DIR/$1" executable="$2" source_binary="$3" bundle_id="$4" name="$5"
	rm -rf "$bundle_dir"
	mkdir -p "$bundle_dir/Contents/MacOS"
	cp "$source_binary" "$bundle_dir/Contents/MacOS/$executable"
	chmod 755 "$bundle_dir/Contents/MacOS/$executable"
	mkdir -p "$bundle_dir/Contents/Resources"
	python3 "$ICNS_WRITER" --max-size 256 "$APP_ICON_SOURCE_SET" "$bundle_dir/Contents/Resources/AppIcon.icns"
	cat >"$bundle_dir/Contents/Info.plist" <<EOF_PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleExecutable</key>
	<string>$executable</string>
	<key>CFBundleIconFile</key>
	<string>AppIcon</string>
	<key>CFBundleIdentifier</key>
	<string>$bundle_id</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>$name</string>
	<key>CFBundleDisplayName</key>
	<string>$name</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$(xml_escape "$VERSION")</string>
	<key>CFBundleVersion</key>
	<string>$(xml_escape "$VERSION")</string>
	<key>LSMinimumSystemVersion</key>
	<string>15.0</string>
	<key>LSUIElement</key>
	<true/>
$(usage_descriptions "$name")
</dict>
</plist>
EOF_PLIST
	/usr/bin/plutil -lint -s "$bundle_dir/Contents/Info.plist"
}

# write_screen_bundle: GhostexScreen.app with the licence texts build-screen-helper.sh stages beside
# the binary (GPL for the helper, MIT for voxl, BSD for Opus) and the versions in it.
write_screen_bundle() {
	local licence
	write_bundle "$SCREEN_BUNDLE" ghostex-screen "$SCREEN_BINARY" com.madda.ghostex.screen "Ghostex Screen"
	for licence in LICENSE.ghostex-screen SOURCES.ghostex-screen LICENSE.voxl LICENSE.opus; do
		cp "$(dirname "$SCREEN_BINARY")/$licence" "$PACKAGE_DIR/$SCREEN_BUNDLE/Contents/Resources/$licence"
	done
}

if [[ "$SCREEN_ONLY" == 1 ]]; then
	write_screen_bundle
	exit 0
fi

mkdir -p "$PACKAGE_DIR/bin"
write_bundle "$GXSERVER_BUNDLE" gxserver "$GXSERVER_BINARY" com.madda.ghostex.gxserver "Ghostex Server"
write_bundle "$ZMX_BUNDLE" zmx "$ZMX_BINARY" com.madda.ghostex.zmx "Ghostex Sessions"
if [[ -n "$TRAY_BINARY" ]]; then
	write_bundle "$TRAY_BUNDLE" ghostex-tray "$TRAY_BINARY" com.madda.ghostex.tray "Ghostex Tray"
else
	rm -rf "${PACKAGE_DIR:?}/$TRAY_BUNDLE"
fi
if [[ -n "$SCREEN_BINARY" ]]; then
	write_screen_bundle
else
	rm -rf "${PACKAGE_DIR:?}/$SCREEN_BUNDLE"
fi
rm -f "$PACKAGE_DIR/bin/gxserver" "$PACKAGE_DIR/bin/zmx" "$PACKAGE_DIR/bin/ghostex"
ln -s "../$GXSERVER_BUNDLE/Contents/MacOS/gxserver" "$PACKAGE_DIR/bin/gxserver"
ln -s "../$ZMX_BUNDLE/Contents/MacOS/zmx" "$PACKAGE_DIR/bin/zmx"
# The public ghostex/gx CLI is gxserver started under the name `ghostex` (CDXC:Release 2026-10-23 in server/src/main.rs).
ln -s gxserver "$PACKAGE_DIR/bin/ghostex"
