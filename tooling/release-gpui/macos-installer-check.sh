#!/usr/bin/env bash
set -euo pipefail

# Installs Ghostex with the finished Mac installer and looks at what it left behind.
#
# Usage: macos-installer-check.sh <published ghostex-<version>-arm64.dmg> <installer.dmg> <report folder>
#
# For a throwaway Mac only (the trial workflow's runner): it installs, closes and replaces /Applications/Ghostex.app.
# What it can't see is on the real-Mac list in ai/mac-installer.md: permissions a person already gave Ghostex, and a
# restart of the computer.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$SCRIPT_DIR/common.sh"

[[ $# -eq 3 ]] || {
	echo "Usage: macos-installer-check.sh <published.dmg> <installer.dmg> <report folder>" >&2
	exit 2
}
[[ "${GITHUB_ACTIONS:-}" == true ]] || {
	echo "This replaces /Applications/Ghostex.app, so it runs on a GitHub Actions Mac only." >&2
	exit 1
}
PUBLISHED="$1"
INSTALLER_DMG="$2"
REPORT="$3"
NAME="Install Ghostex"
DOWNLOADED_AT="/Volumes/$NAME"
APP=/Applications/Ghostex.app
WORK="$(mktemp -d "${RUNNER_TEMP:-/tmp}/installer-check-XXXXXX")"
mkdir -p "$REPORT" "$WORK/published" "$WORK/installer" "$WORK/project"
FAILED=0
KEPT_PID=""
PRESSED_AT=""

pass() { printf 'PASS  %s\n' "$1" | tee -a "$REPORT/report.txt"; }
fail() {
	printf 'FAIL  %s\n' "$1" | tee -a "$REPORT/report.txt"
	FAILED=1
}
note() { printf 'NOTE  %s\n' "$1" | tee -a "$REPORT/report.txt"; }
try() {
	local what="$1"
	shift
	if "$@" >>"$REPORT/details.txt" 2>&1; then pass "$what"; else fail "$what"; fi
}

cleanup() {
	hdiutil detach -quiet -force "$WORK/published" 2>/dev/null || true
	hdiutil detach -quiet -force "$WORK/installer" 2>/dev/null || true
	hdiutil detach -quiet -force "$DOWNLOADED_AT" 2>/dev/null || true
	[[ -z "$KEPT_PID" ]] || kill "$KEPT_PID" 2>/dev/null || true
	rm -rf "$WORK"
}
trap cleanup EXIT

main_pid() { pgrep -xo Ghostex || true; }

# Waits until the Ghostex at $APP runs under a pid other than $1, taking a picture each second. $3 is when the wait began.
wait_for_ghostex() {
	local before="$1" name="$2" started="${3:-$SECONDS}" pid
	while ((SECONDS - started < 120)); do
		screencapture -x "$REPORT/$name-$(printf '%03d' "$((SECONDS - started))").png" 2>/dev/null || true
		pid="$(main_pid)"
		if [[ -n "$pid" && "$pid" != "$before" && "$(ps -o comm= -p "$pid")" == "$APP/Contents/MacOS/Ghostex" ]]; then
			pass "$name: Ghostex was open $((SECONDS - started)) s after the double-click"
			return 0
		fi
		sleep 1
	done
	fail "$name: Ghostex did not open within 120 s"
	return 1
}

look_at_installed_app() {
	local name="$1" difference marks
	try "$name: signature is whole" codesign --verify --deep --strict "$APP"
	try "$name: Apple's approval is attached to the app" xcrun stapler validate "$APP"
	try "$name: macOS would let it open" spctl --assess --type execute -vv "$APP"
	# Stapling adds one file, Contents/CodeResources; everything else is the published app.
	difference="$(diff -r "$WORK/published/Ghostex.app" "$APP" | grep -vxF "Only in $APP/Contents: CodeResources" || true)"
	if [[ -z "$difference" ]]; then
		pass "$name: same files as the published app"
	else
		fail "$name: files differ from the published app"
		printf '%s\n' "$difference" | head -50 >>"$REPORT/details.txt"
	fi
	marks="$(xattr -r "$APP")"
	if [[ "$marks" == *com.apple.quarantine* ]]; then
		fail "$name: files are marked as downloaded"
	else
		pass "$name: no file is marked as downloaded"
	fi
}

# The server has to belong to Ghostex, never to the installer, or macOS asks for its permissions again.
look_at_processes() {
	local name="$1" pid server started=$SECONDS
	pid="$(main_pid)"
	if [[ "$(ps -o ppid= -p "$pid" | tr -d ' ')" == 1 ]]; then
		pass "$name: macOS opened Ghostex"
	else
		fail "$name: Ghostex was started by another program"
	fi
	while ((SECONDS - started < 60)) && ! server="$(pgrep -xo gxserver)"; do sleep 2; done
	if [[ -z "${server:-}" ]]; then
		fail "$name: Ghostex's server did not start"
		return 0
	fi
	ps -axo pid,ppid,lstart,command | grep -iE 'ghostex|gxserver' >>"$REPORT/details.txt" || true
	for pid in "$pid" "$server"; do
		sudo launchctl procinfo "$pid" 2>/dev/null | grep -iE 'responsible|program path' >>"$REPORT/responsible.txt" || true
	done
	if [[ ! -s "$REPORT/responsible.txt" ]]; then
		note "$name: this macOS did not say which app the server belongs to"
	elif [[ "$(grep -i responsible "$REPORT/responsible.txt")" == *'Install Ghostex'* ]]; then
		fail "$name: the server or Ghostex belongs to the installer"
	else
		pass "$name: neither the server nor Ghostex belongs to the installer"
	fi
}

# Opens the installer the way a person does after downloading it: the disk image carries a browser's mark, so macOS asks
# before it opens the app in it. Apple's servers can't be reached meanwhile, so only the attached approvals count.
open_as_downloaded() {
	local copy="$WORK/downloaded.dmg" hosts="$WORK/hosts" started
	cp "$INSTALLER_DMG" "$copy"
	xattr -w com.apple.quarantine "0083;$(printf '%08x' "$(date +%s)");Safari;$(uuidgen)" "$copy"
	cp /etc/hosts "$hosts"
	printf '127.0.0.1 %s\n' api.apple-cloudkit.com ocsp.apple.com ocsp2.apple.com crl.apple.com |
		sudo tee -a /etc/hosts >/dev/null
	sudo dscacheutil -flushcache
	sudo killall -HUP mDNSResponder || true
	if curl -s --max-time 5 -o /dev/null https://api.apple-cloudkit.com; then
		note "downloaded: Apple's servers could still be reached"
	else
		pass "downloaded: Apple's servers can't be reached during this install"
	fi

	open "$copy"
	started=$SECONDS
	while [[ ! -d "$DOWNLOADED_AT/$NAME.app" ]] && ((SECONDS - started < 60)); do sleep 1; done
	sleep 3
	screencapture -x "$REPORT/disk-image.png" 2>/dev/null || true
	if [[ ! -d "$DOWNLOADED_AT/$NAME.app" ]]; then
		fail "downloaded: the disk image did not open"
		return 1
	fi
	# While macOS asks, the installer's process is there already and waits.
	open "$DOWNLOADED_AT/$NAME.app" >>"$REPORT/details.txt" 2>&1 &
	started=$SECONDS
	while ! macos_asks; do
		if ((SECONDS - started > 20)); then
			if pgrep -xq "$NAME"; then
				note "downloaded: macOS opened the installer without asking"
				return 0
			fi
			fail "downloaded: macOS neither asked nor opened the installer"
			return 1
		fi
		sleep 1
	done
	sleep 1
	screencapture -x "$REPORT/downloaded-question.png" 2>/dev/null || true
	press_open >>"$REPORT/details.txt" 2>&1 || true
	sleep 1
	if macos_asks; then
		PRESSED_AT=""
		note "downloaded: not tested, the question could not be answered on this Mac"
		return 1
	fi
	pass "downloaded: macOS asks once, and Open starts the installer"
}

macos_asks() {
	[[ "$(osascript -e 'tell application "System Events" to count windows of process "CoreServicesUIAgent"' 2>>"$REPORT/details.txt")" =~ ^[1-9] ]]
}

# Presses Open in macOS's question. When the question ignores that, a mouse click in the button's middle.
press_open() {
	local middle
	middle="$(osascript -l JavaScript -e '
		function run() {
			var question = Application("System Events").processes.byName("CoreServicesUIAgent").windows[0]
			var left = question.uiElements(), seen = []
			while (left.length) {
				var part = left.shift(), role = part.role(), name = part.name() || part.title()
				seen.push(role + " " + name)
				if (role === "AXButton" && name === "Open") {
					var at = part.position(), size = part.size()
					try { part.actions.byName("AXPress").perform() } catch (err) { console.log("press: " + err) }
					return Math.round(at[0] + size[0] / 2) + " " + Math.round(at[1] + size[1] / 2)
				}
				try { left = left.concat(part.uiElements()) } catch (err) {}
			}
			console.log("no Open among: " + seen.join(" | "))
			return ""
		}' 2>>"$REPORT/details.txt")"
	PRESSED_AT=$SECONDS
	echo "Open is at $middle"
	sleep 2
	macos_asks || return 0
	[[ -n "$middle" ]] || return 1
	echo "It ignored the press, so a mouse click"
	osascript -l JavaScript -e '
		ObjC.import("CoreGraphics")
		function run(argv) {
			var at = $.CGPointMake(Number(argv[0]), Number(argv[1]))
			;[$.kCGEventMouseMoved, $.kCGEventLeftMouseDown, $.kCGEventLeftMouseUp].forEach(function (kind) {
				$.CGEventPost($.kCGHIDEventTap, $.CGEventCreateMouseEvent($(), kind, at, $.kCGMouseButtonLeft))
				delay(0.2)
			})
		}' ${middle}
	PRESSED_AT=$SECONDS
	sleep 2
}

reach_apple_again() {
	sudo cp "$WORK/hosts" /etc/hosts
	sudo dscacheutil -flushcache
	sudo killall -HUP mDNSResponder || true
}

# A program left running in a Ghostex terminal has to live through the change of app, as it does through an update.
leave_a_session_running() {
	local cli="$APP/Contents/Resources/CLI/ghostex" started=$SECONDS
	{
		"$cli" create-session kept --no-project --start --cwd "$WORK/project" &&
			sleep 3 &&
			"$cli" send-text kept 'echo $$ >kept.pid; exec sleep 9000' &&
			"$cli" send-enter kept
	} >>"$REPORT/details.txt" 2>&1 || true
	while [[ ! -s "$WORK/project/kept.pid" ]] && ((SECONDS - started < 30)); do sleep 1; done
	KEPT_PID="$(cat "$WORK/project/kept.pid" 2>/dev/null || true)"
	[[ -n "$KEPT_PID" ]] || fail "session: no program could be left running in a Ghostex terminal"
}

look_at_the_kept_session() {
	local name="$1" cli="$APP/Contents/Resources/CLI/ghostex" started=$SECONDS sessions
	[[ -n "$KEPT_PID" ]] || return 0
	if [[ "$(ps -o comm= -p "$KEPT_PID")" == *sleep ]]; then
		pass "$name: the program in an open terminal kept running"
	else
		fail "$name: the program in an open terminal ended"
	fi
	while ((SECONDS - started < 30)); do
		sessions="$("$cli" sessions 2>&1 || true)"
		printf '%s\n' "$sessions" >>"$REPORT/details.txt"
		if [[ "$(grep -A1 -w kept <<<"$sessions")" == *running* ]]; then
			pass "$name: its session is still in Ghostex"
			return 0
		fi
		sleep 2
	done
	fail "$name: its session is gone from Ghostex"
}

# A Ghostex someone built from source has another identifier and another signature. The installer has to notice that it is
# open all the same, and close it before it puts the released one in its place. The developer build makes Ghostex's own
# keys here, as it does on the Mac of somebody who works on Ghostex. macOS then asks for the keychain password when the
# released one reads them, whatever put it there; that question is noted and never answered.
look_at_a_developer_build() {
	local name=over-a-developer-build before asked inode started=$SECONDS
	osascript -e 'tell application id "com.madda.ghostex.host" to quit' >>"$REPORT/details.txt" 2>&1 || true
	while ((SECONDS - started < 20)) && [[ -n "$(main_pid)" ]]; do sleep 1; done
	if [[ -n "$(main_pid)" ]]; then
		note "$name: not tested, Ghostex could not be closed first"
		return 0
	fi
	rm -rf "$HOME/Applications/Ghostex.app"
	while security delete-generic-password -s dev.ghostex.keys >/dev/null 2>&1; do :; done
	if ! {
		/usr/libexec/PlistBuddy -c 'Set :CFBundleIdentifier com.madda.ghostex.gpui' "$APP/Contents/Info.plist" &&
			codesign --force --sign - "$APP" &&
			open "$APP"
	} >>"$REPORT/details.txt" 2>&1; then
		note "$name: not tested, this Mac does not allow changing the app"
		return 0
	fi
	started=$SECONDS
	while ((SECONDS - started < 60)) && [[ -z "$(main_pid)" ]]; do sleep 1; done
	before="$(main_pid)"
	if [[ -z "$before" ]] || ! sleep 12 || ! homebrew_finds com.madda.ghostex.gpui; then
		fail "$name: the developer build did not open"
		return 0
	fi
	inode="$(stat -f %i "$APP")"
	open "$INSTALLER"
	sleep 5
	screencapture -x "$REPORT/developer-build-question.png" 2>/dev/null || true
	asked="$(osascript -e "tell application \"System Events\" to get name of buttons of window 1 of process \"$NAME\"" 2>>"$REPORT/details.txt" || true)"
	if [[ "$asked" == *'Close and install'* && "$(main_pid)" == "$before" && "$(stat -f %i "$APP")" == "$inode" ]]; then
		pass "$name: the installer asks before it closes it, and changed nothing yet"
	else
		fail "$name: the installer did not ask first (its buttons: ${asked:-none})"
	fi
	# The button itself, not Return: another question of macOS may be in front.
	osascript -e "tell application \"System Events\" to click button \"Close and install\" of window 1 of process \"$NAME\"" >>"$REPORT/details.txt" 2>&1 || true
	if wait_for_ghostex "$before" "$name"; then
		if ps -p "$before" >/dev/null; then
			fail "$name: the developer build still runs"
		else
			pass "$name: the developer build was closed"
		fi
		look_at_installed_app "$name"
		sleep 10
		screencapture -x "$REPORT/over-a-developer-build-afterwards.png" 2>/dev/null || true
		if pgrep -xq SecurityAgent; then
			note "$name: afterwards macOS asks for a password (over-a-developer-build-afterwards.png)"
		else
			note "$name: afterwards macOS asks for no password"
		fi
	fi
}

# What an account without administrator rights meets: it can't change Applications, where Ghostex already is.
look_at_locked_applications() {
	local name=for-me-only shared="$APP" inode
	inode="$(stat -f %i "$shared")"
	sudo chown root:wheel /Applications && sudo chmod 755 /Applications || true
	if [[ -w /Applications ]]; then
		note "$name: not tested, Applications could not be locked on this Mac"
		return 0
	fi
	open "$INSTALLER"
	sleep 5
	screencapture -x "$REPORT/locked-question.png" 2>/dev/null || true
	osascript -e 'tell application "System Events" to keystroke return' >>"$REPORT/details.txt" 2>&1 || true
	APP="$HOME/Applications/Ghostex.app"
	if wait_for_ghostex "" "$name"; then
		look_at_installed_app "$name"
		[[ "$(stat -f %i "$shared")" == "$inode" ]] && pass "$name: the Ghostex in Applications was not touched" ||
			fail "$name: the Ghostex in Applications changed"
	fi
	APP="$shared"
	sudo chown root:admin /Applications && sudo chmod 775 /Applications || true
}

# Homebrew closes an app by its bundle id before it uninstalls or upgrades it, with the two requests below, for up to
# 10 s (uninstall_quit in Homebrew/brew, cask/artifact/abstract_uninstall/processes.rb). Its ghostex file names
# com.madda.ghostex.gpui, which no release carries; Homebrew/homebrew-cask#314699 corrects it. This says nothing about
# the installer.
homebrew_finds() {
	osascript -l JavaScript -e '
		ObjC.import("stdlib")
		function run(argv) {
			try { if (Application(argv[0]).running()) $.exit(0) } catch (err) {}
			$.exit(1)
		}' "$1" >>"$REPORT/details.txt" 2>&1
}

look_at_homebrew_quit() {
	local id=com.madda.ghostex.host log="$REPORT/homebrew-quit.txt" pid asker started
	pid="$(main_pid)"
	if [[ -z "$pid" ]]; then
		note "homebrew: not tested, Ghostex is not open"
		return 0
	fi
	if homebrew_finds com.madda.ghostex.gpui; then
		fail "homebrew: the old name finds an open app too"
	else
		pass "homebrew: the old name finds no open app"
	fi
	if homebrew_finds "$id"; then
		pass "homebrew: the new name finds the open Ghostex"
	else
		fail "homebrew: the new name does not find the open Ghostex"
		return 0
	fi

	started=$SECONDS
	osascript -l JavaScript -e '
		ObjC.import("stdlib")
		function run(argv) {
			var app = Application(argv[0])
			try { app.quit() } catch (err) {
				console.log(err)
				if (app.running()) $.exit(1)
			}
			$.exit(0)
		}' "$id" >"$log" 2>&1 &
	asker=$!
	while ((SECONDS - started < 10)) && ps -p "$pid" >/dev/null; do sleep 0.2; done
	screencapture -x "$REPORT/homebrew-quit.png" 2>/dev/null || true
	# Waiting for a permission question nobody answers, it would never end.
	kill "$asker" 2>/dev/null || true
	wait "$asker" 2>/dev/null || true
	if grep -q -e '-1743' -e 'Not authorized' "$log"; then
		note "homebrew: not tested, this Mac does not allow asking an app to quit"
	elif ps -p "$pid" >/dev/null; then
		fail "homebrew: its quit request did not close the open Ghostex within 10 s"
	else
		pass "homebrew: its quit request closed the open Ghostex in $((SECONDS - started)) s"
		sleep 5
		if [[ -z "$(main_pid)" ]]; then pass "homebrew: Ghostex stayed closed"; else fail "homebrew: Ghostex opened again by itself"; fi
	fi
}

INSTALLER="$WORK/installer/$NAME.app"
sw_vers | tee -a "$REPORT/details.txt"
spctl --status >>"$REPORT/details.txt" 2>&1 || true
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$WORK/published" "$PUBLISHED"
rm -rf "$APP"

# The published image stays open meanwhile, as it does for many people after installing from it: the installer's window
# has to show its own picture all the same (disk-image.png).
# First, while this Mac has never seen the installer: an approval macOS looked up earlier would be remembered.
OPENED=0
open_as_downloaded && OPENED=1
if [[ "$OPENED" == 0 ]]; then
	reach_apple_again
	killall CoreServicesUIAgent "$NAME" 2>/dev/null || true
fi

hdiutil attach -quiet -noautoopen -readonly -mountpoint "$WORK/installer" "$INSTALLER_DMG"
[[ "$OPENED" == 1 ]] || open "$INSTALLER"
INSTALLED=0
wait_for_ghostex "" first-install "$PRESSED_AT" && INSTALLED=1
[[ "$OPENED" == 0 ]] || reach_apple_again
if [[ "$INSTALLED" == 1 ]]; then
	look_at_installed_app first-install
	look_at_processes first-install

	# Again with Ghostex open: the installer asks first, and Return presses its first button.
	leave_a_session_running
	before="$(main_pid)"
	inode="$(stat -f %i "$APP")"
	sleep 5
	open "$INSTALLER"
	sleep 5
	screencapture -x "$REPORT/question.png" 2>/dev/null || true
	if osascript -e 'tell application "System Events" to keystroke return' >>"$REPORT/details.txt" 2>&1; then
		if wait_for_ghostex "$before" over-an-open-ghostex; then
			[[ "$(stat -f %i "$APP")" != "$inode" ]] && pass "over-an-open-ghostex: the app was replaced" ||
				fail "over-an-open-ghostex: the old app is still there"
			look_at_installed_app over-an-open-ghostex
			look_at_processes over-an-open-ghostex
			look_at_the_kept_session over-an-open-ghostex
		fi
	else
		note "over-an-open-ghostex: not tested, this Mac does not allow pressing keys"
	fi
fi
try "disk image: signed and approved" xcrun stapler validate "$INSTALLER_DMG"
try "installer: signature is whole" codesign --verify --deep --strict "$INSTALLER"
try "installer: macOS would let it open" spctl --assess --type execute -vv "$INSTALLER"

# Near the end, because it closes Ghostex.
look_at_homebrew_quit
look_at_locked_applications
look_at_a_developer_build

cat "$REPORT/report.txt"
exit "$FAILED"
