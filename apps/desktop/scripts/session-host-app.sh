# shellcheck shell=bash
# Builds the session host app inside the desktop app's bundle:
#
#   <App>.app/Contents/Helpers/GhostexSessionHost.app
#     Contents/MacOS/GhostexSessionHost                       does nothing and exits
#     Contents/Resources/Web/gxserver/GhostexSessions.app     zmx, as in the app itself
#
# Sourced by build-macos-app.sh, which defines the paths and the stage_* functions used here.
#
# CDXC:Zmx 2026-12-23 WHY: gxserver clones this app, not the whole Ghostex.app, for session daemons
# to run from (the reasons are in server/src/zmx/session_host.rs). macOS gives a session Ghostex's
# privacy grants because the app its zmx sits in has Ghostex's bundle identifier and signature, so
# this app carries both. The rest of its Info.plist follows from sharing that identifier:
# - It is made from an allow-list of the app's keys, so a document type, link or update key the app
#   gains later cannot reach it. A claim would put every clone in Finder's Open With.
# - CFBundleVersion is 0. Of two apps with one identifier LaunchServices prefers the higher
#   version, and at the same version the path that sorts first (tried on 2026-12-23): a clone's
#   path, when Ghostex is installed in the home folder.
# - The name, icon and usage strings are the app's: permission prompts show them.
# Its program carries the app program's LC_UUID, because Local Network privacy finds an app's
# program by that id (Apple TN3179) and both answer to one identifier. The shared id is on purpose,
# although TN3179 asks for a unique one: Orca, which ships the same kind of app, saw two ids under
# one identifier replace each other and block connections (stablyai/orca,
# docs/agents-md-refs/macos-daemon-tcc-attribution.md).
# An ad hoc signature names one exact program, so there this app could never share Ghostex's grants;
# such a build ships without it and gxserver clones the whole app.
# SEE-ALSO: the signing and the check of the shared signature in codesign-gpui-app.sh,
# SESSION_HOST_IN_APP in server/src/zmx/session_host.rs.
stage_session_host_app() {
	local session_host_app="$APP_PATH/Contents/Helpers/GhostexSessionHost.app"
	local build_dir="$GPUI_DIR/build/macos-session-host/$GHOSTEX_MACOS_ARCH/$APP_NAME"
	local sessions_source="$GXSERVER_SOURCE_DIR/GhostexSessions.app"

	if [[ "${GHOSTEX_GPUI_SIGN_IDENTITY:--}" == "-" ]]; then
		rm -rf "$session_host_app"
		# Ad-hoc builds carry no session host app, so keep GhostexSessions.app under Web/gxserver.
		stage_tree_if_changed "$sessions_source" "$WEB_DIR/gxserver/GhostexSessions.app"
		ensure_symlink "../GhostexSessions.app/Contents/MacOS/zmx" "$WEB_DIR/gxserver/bin/zmx"
		ensure_symlink "../gxserver/GhostexSessions.app/Contents/MacOS/zmx" "$WEB_DIR/bin/zmx"
	else
		mkdir -p "$build_dir" "$session_host_app/Contents"
		printf 'int main(void) { return 0; }\n' |
			xcrun clang -x c -Os -arch "$GHOSTEX_MACOS_ARCH" -mmacosx-version-min=15.0 -o "$build_dir/program.new" -
		python3 - "$APP_PATH" "$build_dir" <<'PY_SESSION_HOST'
import os
import plistlib
import struct
import sys

app_path, build_dir = sys.argv[1:]
LC_UUID = 0x1B
MACH_HEADER_64_SIZE = 32
KEPT_KEYS = (
    "CFBundleDevelopmentRegion",
    "CFBundleIconFile",
    "CFBundleIdentifier",
    "CFBundleInfoDictionaryVersion",
    "CFBundleName",
    "CFBundlePackageType",
    "CFBundleShortVersionString",
    "LSMinimumSystemVersion",
)


def uuid_range(program):
    """Where the 16 bytes of LC_UUID are in a one-architecture 64-bit Mach-O."""
    offset = MACH_HEADER_64_SIZE
    for _ in range(struct.unpack_from("<I", program, 16)[0]):
        command, size = struct.unpack_from("<II", program, offset)
        if command == LC_UUID:
            return slice(offset + 8, offset + 24)
        offset += size
    sys.exit("The session host app needs an LC_UUID in the app's program and in its own.")


def replace_if_changed(path, content):
    """Keeps an unchanged file's modification time, so its staged copy and signature are reused."""
    if os.path.exists(path):
        with open(path, "rb") as file:
            if file.read() == content:
                return
    with open(path, "wb") as file:
        file.write(content)


with open(os.path.join(app_path, "Contents/Info.plist"), "rb") as file:
    app_info = plistlib.load(file)
with open(os.path.join(app_path, "Contents/MacOS", app_info["CFBundleExecutable"]), "rb") as file:
    app_program = file.read(1 << 16)  # LC_UUID is among the load commands at the start.
with open(os.path.join(build_dir, "program.new"), "rb") as file:
    program = bytearray(file.read())
program[uuid_range(program)] = app_program[uuid_range(app_program)]
replace_if_changed(os.path.join(build_dir, "program"), bytes(program))

info = {key: value for key, value in app_info.items() if key in KEPT_KEYS or key.endswith("UsageDescription")}
info.update(CFBundleExecutable="GhostexSessionHost", CFBundleVersion="0", LSUIElement=True)
replace_if_changed(os.path.join(build_dir, "Info.plist"), plistlib.dumps(info))
PY_SESSION_HOST

		stage_file_if_changed "$build_dir/program" "$session_host_app/Contents/MacOS/GhostexSessionHost" 0755
		stage_file_if_changed "$build_dir/Info.plist" "$session_host_app/Contents/Info.plist" 0644
		stage_file_if_changed "$sessions_source/Contents/Resources/AppIcon.icns" "$session_host_app/Contents/Resources/AppIcon.icns" 0644
		stage_tree_if_changed "$sessions_source" "$session_host_app/Contents/Resources/Web/gxserver/GhostexSessions.app"

		# Ship zmx once inside GhostexSessionHost.app so GhostexSessionHost.app stays a complete,
		# self-contained signed bundle (zero outward symlinks for clonefile/TCC/Sparkle updates),
		# and point Web/gxserver/bin/zmx and Web/bin/zmx into it via bundle-internal symlinks.
		rm -rf "$WEB_DIR/gxserver/GhostexSessions.app"
		ensure_symlink "../../../../Helpers/GhostexSessionHost.app/Contents/Resources/Web/gxserver/GhostexSessions.app/Contents/MacOS/zmx" "$WEB_DIR/gxserver/bin/zmx"
		ensure_symlink "../../../Helpers/GhostexSessionHost.app/Contents/Resources/Web/gxserver/GhostexSessions.app/Contents/MacOS/zmx" "$WEB_DIR/bin/zmx"
	fi

	if [[ ! -x "$WEB_DIR/gxserver/bin/zmx" ]]; then
		echo "The gxserver package's bin/zmx link does not resolve inside the bundle." >&2
		exit 1
	fi
	if [[ ! -x "$WEB_DIR/bin/zmx" ]]; then
		echo "Web/bin/zmx does not resolve to a zmx binary inside the bundle." >&2
		exit 1
	fi
}
