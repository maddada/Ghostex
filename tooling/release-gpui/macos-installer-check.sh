#!/usr/bin/env bash
set -euo pipefail

# Installs Ghostex with the finished Mac installer and looks at what it left behind.
#
# Usage: macos-installer-check.sh <published ghostex-<version>-arm64.dmg> <installer.dmg> <report folder>
#
# For a throwaway Mac only (the trial workflow's runner): it installs, closes and replaces /Applications/Ghostex.app.
# What it can't see is on the real-Mac list in ai/mac-installer.md: Apple's "downloaded from the internet" question,
# Mac permissions, an account without administrator rights, and Ghostex updating itself.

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
APP=/Applications/Ghostex.app
MAIN="$APP/Contents/MacOS/Ghostex"
WORK="$(mktemp -d "${RUNNER_TEMP:-/tmp}/installer-check-XXXXXX")"
mkdir -p "$REPORT" "$WORK/published" "$WORK/installer"
FAILED=0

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
	rm -rf "$WORK"
}
trap cleanup EXIT

main_pid() { pgrep -xo Ghostex || true; }

# Waits until the Ghostex in Applications runs under a pid other than $1, taking a picture each second.
wait_for_ghostex() {
	local before="$1" name="$2" started=$SECONDS pid
	while ((SECONDS - started < 120)); do
		screencapture -x "$REPORT/$name-$(printf '%03d' "$((SECONDS - started))").png" 2>/dev/null || true
		pid="$(main_pid)"
		if [[ -n "$pid" && "$pid" != "$before" && "$(ps -o comm= -p "$pid")" == "$MAIN" ]]; then
			pass "$name: Ghostex was open $((SECONDS - started)) s after the double-click"
			return 0
		fi
		sleep 1
	done
	fail "$name: Ghostex did not open within 120 s"
	return 1
}

look_at_installed_app() {
	local name="$1" difference
	try "$name: signature is whole" codesign --verify --deep --strict "$APP"
	try "$name: Apple's approval is attached to the app" xcrun stapler validate "$APP"
	try "$name: macOS would let it open" spctl --assess --type execute -vv "$APP"
	# Stapling adds one file, Contents/CodeResources; everything else is the published app.
	difference="$(diff -r "$WORK/published/Ghostex.app" "$APP" | grep -v '^Only in /Applications/Ghostex.app/Contents: CodeResources$' || true)"
	if [[ -z "$difference" ]]; then
		pass "$name: same files as the published app"
	else
		fail "$name: files differ from the published app"
		printf '%s\n' "$difference" | head -50 >>"$REPORT/details.txt"
	fi
	if xattr -r "$APP" | grep -q com.apple.quarantine; then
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
	elif grep -i responsible "$REPORT/responsible.txt" | grep -q 'Install Ghostex'; then
		fail "$name: the server or Ghostex belongs to the installer"
	else
		pass "$name: neither the server nor Ghostex belongs to the installer"
	fi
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

sw_vers >>"$REPORT/details.txt"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$WORK/published" "$PUBLISHED"
try "disk image: signed and approved" xcrun stapler validate "$INSTALLER_DMG"

hdiutil attach -quiet -noautoopen -readonly -mountpoint "$WORK/installer" "$INSTALLER_DMG"
INSTALLER="$WORK/installer/Install Ghostex.app"
try "installer: signature is whole" codesign --verify --deep --strict "$INSTALLER"
try "installer: macOS would let it open" spctl --assess --type execute -vv "$INSTALLER"

rm -rf "$APP"
open "$INSTALLER"
if wait_for_ghostex "" first-install; then
	look_at_installed_app first-install
	look_at_processes first-install

	# Again with Ghostex open: the installer asks first, and Return presses its first button.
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
		fi
	else
		note "over-an-open-ghostex: not tested, this Mac does not allow pressing keys"
	fi
fi

# Last, because it closes Ghostex.
look_at_homebrew_quit

cat "$REPORT/report.txt"
exit "$FAILED"
