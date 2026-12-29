#!/usr/bin/env bash
set -euo pipefail

# Shows whether a permission a person gave Ghostex lives through the small Mac installer.
#
# Usage: macos-installer-permission-check.sh <older published .dmg> <installer.dmg> <report folder>
#
# For a throwaway Mac only (the installer workflow's runner). The older release comes first, because over the same
# version the installer would put back the very same app. Settings > System > Permissions has Allow pressed for the
# microphone, then Allow in macOS's own question. After the installer replaced Ghostex, the new one has to find the
# microphone allowed without a question. Taking the permission away at the end has to show too: without that, "allowed"
# would prove nothing.
#
# The microphone, not folders: GitHub's Macs run without System Integrity Protection, and there any program may open
# Documents.

[[ $# -eq 3 ]] || {
	echo "Usage: macos-installer-permission-check.sh <older.dmg> <installer.dmg> <report folder>" >&2
	exit 2
}
[[ "${GITHUB_ACTIONS:-}" == true ]] || {
	echo "This replaces /Applications/Ghostex.app, so it runs on a GitHub Actions Mac only." >&2
	exit 1
}
OLDER="$1"
INSTALLER_DMG="$2"
REPORT="$3"
APP=/Applications/Ghostex.app
CLI="$APP/Contents/Resources/CLI/ghostex"
WORK="$(mktemp -d "${RUNNER_TEMP:-/tmp}/permission-check-XXXXXX")"
mkdir -p "$REPORT" "$WORK/older" "$WORK/installer" "$WORK/project"
FAILED=0

pass() { printf 'PASS  %s\n' "$1" | tee -a "$REPORT/report.txt"; }
fail() {
	printf 'FAIL  %s\n' "$1" | tee -a "$REPORT/report.txt"
	FAILED=1
}
give_up() {
	fail "$1"
	exit 1
}
picture() { screencapture -x "$REPORT/$1.png" 2>/dev/null || true; }

cleanup() {
	picture last
	find "$HOME/Library/Application Support/Ghostex" -name mac-permissions.json -print -exec cat {} \; >>"$REPORT/details.txt" 2>&1 || true
	words >>"$REPORT/words-at-the-end.txt" 2>/dev/null || true
	log show --last 10m --style compact --info --predicate 'subsystem == "com.apple.TCC"' 2>/dev/null |
		grep -E 'Microphone|AUTHREQ_RESULT' | cut -c1-500 | tail -300 >"$REPORT/permissions-macos-log.txt" || true
	hdiutil detach -quiet -force "$WORK/older" 2>/dev/null || true
	hdiutil detach -quiet -force "$WORK/installer" 2>/dev/null || true
	rm -rf "$WORK"
}
trap cleanup EXIT

version() { /usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist"; }
main_pid() { pgrep -xo Ghostex || true; }

# Waits for a Ghostex with another pid than $1 whose own server answers. The command line would start a server itself, so
# it is asked only once the app's server runs.
wait_for_ghostex() {
	local before="$1" started=$SECONDS pid
	while ((SECONDS - started < 120)); do
		pid="$(main_pid)"
		if [[ -n "$pid" && "$pid" != "$before" ]] && pgrep -xq gxserver && sleep 3 &&
			"$CLI" sessions >>"$REPORT/details.txt" 2>&1; then
			return 0
		fi
		sleep 1
	done
	return 1
}

# Reads the words on the screen. `words` prints them with their middles; `words <row> <button>` prints the middle of the
# button in the line of the row that begins with <row>.
cat >"$WORK/words.swift" <<'SWIFT'
import AppKit
import Vision

let arguments = CommandLine.arguments
let shot = NSImage(contentsOfFile: arguments[1])!.cgImage(forProposedRect: nil, context: nil, hints: nil)!
let screen = CGDisplayBounds(CGMainDisplayID())

// Larger, because the fast reading below misses small letters.
let large = CGContext(
	data: nil, width: shot.width * 3, height: shot.height * 3, bitsPerComponent: 8, bytesPerRow: 0,
	space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
large.interpolationQuality = .high
large.draw(shot, in: CGRect(x: 0, y: 0, width: large.width, height: large.height))

func read(_ level: VNRequestTextRecognitionLevel) throws -> [VNRecognizedText] {
	let request = VNRecognizeTextRequest()
	request.recognitionLevel = level
	request.usesLanguageCorrection = false
	try VNImageRequestHandler(cgImage: large.makeImage()!).perform([request])
	return (request.results ?? []).compactMap { $0.topCandidates(1).first }
}

// GitHub's macOS 27 can't load the accurate reading (seen on 27.0.1, 2026-12-28).
let texts = try (try? read(.accurate)) ?? read(.fast)

// The fast reading takes i, l, I and 1 for one another ("Mlcrophone" on macOS 27, 2026-12-29).
func alike(_ word: String) -> String { String(word.map { "lI1".contains($0) ? "i" : $0 }) }

func middle(_ text: VNRecognizedText, _ part: Range<String.Index>) -> CGPoint? {
	guard let box = try? text.boundingBox(for: part)?.boundingBox else { return nil }
	return CGPoint(x: box.midX * screen.width, y: (1 - box.midY) * screen.height)
}

if arguments.count < 4 {
	for text in texts {
		if let at = middle(text, text.string.startIndex..<text.string.endIndex) { print("\(Int(at.x)) \(Int(at.y)) \(text.string)") }
	}
} else {
	let row = texts.lazy.filter { alike($0.string).hasPrefix(alike(arguments[2])) }
		.compactMap { middle($0, $0.string.startIndex..<$0.string.endIndex) }.first
	let buttons = texts.compactMap { text in
		text.string.range(of: arguments[3], options: .backwards).flatMap { middle(text, $0) }
	}
	if let row, let button = buttons.min(by: { abs($0.y - row.y) < abs($1.y - row.y) }), abs(button.y - row.y) < 30 {
		print("\(Int(button.x)) \(Int(button.y))")
	}
}
SWIFT
words() {
	screencapture -x "$WORK/words.png"
	"$WORK/words" "$WORK/words.png" "$@"
}

# What the Permissions page says about the microphone, once it says "$1" or after 60 s. The page asks macOS again every
# two seconds.
microphone() {
	local started=$SECONDS state=""
	while ((SECONDS - started < 60)); do
		state="$(words | awk '
			{ name = $3; gsub(/[lI1]/, "i", name) } # as in alike above
			name == "Microphone" { row = $2 }
			{ line[NR] = $2; text[NR] = $0 }
			END {
				for (i = 1; i <= NR; i++)
					if (row && line[i] > row - 25 && line[i] < row + 25 && match(text[i], /(Not allowe?d|Allowe?d|Needs restart|Out of date|Can.t check)/)) {
						said = substr(text[i], RSTART, RLENGTH)
						sub(/allowd/, "allowed", said) # "Allowd" on macOS 27, 2026-12-29
						sub(/Allowd/, "Allowed", said)
						print said
					}
			}' | head -1 || true)"
		[[ "$state" != "$1" ]] || break
		sleep 1
	done
	echo "${state:-not on the page}"
}

click() {
	osascript -l JavaScript -e '
		ObjC.import("CoreGraphics")
		function run(argv) {
			var at = $.CGPointMake(Number(argv[0]), Number(argv[1]))
			;[$.kCGEventMouseMoved, $.kCGEventLeftMouseDown, $.kCGEventLeftMouseUp].forEach(function (kind) {
				$.CGEventPost($.kCGHIDEventTap, $.CGEventCreateMouseEvent($(), kind, at, $.kCGMouseButtonLeft))
				delay(0.2)
			})
		}' "$1" "$2" >>"$REPORT/details.txt" 2>&1
}

# macOS's own permission question: its words, or nothing. "microphone" looks for the one about the microphone only, and
# "press" presses Allow in that one.
question() {
	osascript -l JavaScript - "${1:-}" 2>>"$REPORT/details.txt" <<'JS'
function run(argv) {
	const found = Application('System Events').processes.whose({ name: 'UserNotificationCenter' })
	for (let i = 0; i < found.length; i++) {
		for (const window of found[i].windows()) {
			const left = window.uiElements()
			const texts = []
			let allow = null
			while (left.length) {
				const part = left.shift()
				const role = part.role()
				if (role === 'AXStaticText') texts.push(part.value())
				if (role === 'AXButton' && ['Allow', 'OK'].includes(part.name() || part.title())) allow = part
				try { left.push(...part.uiElements()) } catch (err) {}
			}
			const words = texts.join(' ')
			if (!allow || (argv[0] && !/microphone/i.test(words))) continue
			if (argv[0] === 'press') allow.actions.byName('AXPress').perform()
			return words
		}
	}
	return ''
}
JS
}

# As on a Mac where Ghostex is in use: the first setup is done. It has no Skip, and while it is open it keeps the
# Permissions page's answers to itself. Ghostex reads this file at its start (GpuiFirstRunOnboardingState).
finish_the_setup() {
	local state="$HOME/Library/Application Support/Ghostex/State"
	mkdir -p "$state"
	echo '{"firstLaunchSetupComplete":true}' >"$state/gpui-first-run-onboarding-state.json"
}

open_permissions_page() {
	local started=$SECONDS
	# Just after its start Ghostex can still be out of the command line's reach.
	until "$CLI" settings open --tab macPermissions >>"$REPORT/details.txt" 2>&1; do
		((SECONDS - started < 30)) || return 1
		sleep 1
	done
	sleep 2
	osascript -e 'tell application id "com.madda.ghostex.host" to activate' -e 'delay 1' \
		-e 'tell application "System Events" to keystroke "j" using {command down, shift down}' >>"$REPORT/details.txt" 2>&1
}

# $1 is the step's name: Ghostex has to find the microphone allowed, and nothing may ask.
still_allowed() {
	local state asked
	open_permissions_page || true
	state="$(microphone Allowed)"
	asked="$(question || true)"
	picture "$1"
	if [[ "$state" == Allowed && -z "$asked" ]]; then
		pass "$1: Ghostex $(version) may use the microphone, and macOS asks nothing"
	else
		fail "$1: the page says \"$state\" in Ghostex $(version); macOS asks: ${asked:-nothing}"
	fi
}

sw_vers | tee -a "$REPORT/details.txt"
swiftc -O -o "$WORK/words" "$WORK/words.swift" >>"$REPORT/details.txt" 2>&1 || give_up "the screen reader did not build"

hdiutil attach -quiet -nobrowse -readonly -mountpoint "$WORK/older" "$OLDER"
rm -rf "$APP"
ditto "$WORK/older/Ghostex.app" "$APP"
finish_the_setup
open "$APP"
wait_for_ghostex "" || give_up "before: the older Ghostex did not open"
OLD_VERSION="$(version)"
"$CLI" create-session kept --no-project --start --cwd "$WORK/project" >>"$REPORT/details.txt" 2>&1
open_permissions_page || true
STATE="$(microphone 'Not allowed')"
[[ "$STATE" == 'Not allowed' ]] || give_up "before: the page says \"$STATE\" about the microphone in Ghostex $OLD_VERSION"
pass "before: Ghostex $OLD_VERSION may not use the microphone yet"

STARTED=$SECONDS
BUTTON=""
while [[ -z "$BUTTON" ]] && ((SECONDS - STARTED < 40)); do
	sleep 2
	BUTTON="$(words Microphone Allow || true)"
done
picture permissions-page
words >>"$REPORT/words-on-the-page.txt" || true
[[ -n "$BUTTON" ]] || give_up "before: no Allow for the microphone on the Permissions page"
# shellcheck disable=SC2086
click $BUTTON
STARTED=$SECONDS
ASKED=""
while [[ -z "$ASKED" ]] && ((SECONDS - STARTED < 20)); do
	sleep 1
	ASKED="$(question microphone || true)"
done
picture macos-asks
[[ -n "$ASKED" ]] || give_up "before: macOS did not ask about the microphone"
pass "before: macOS asks: $ASKED"
question press >>"$REPORT/details.txt" || true
STATE="$(microphone Allowed)"
picture macos-answered
[[ "$STATE" == Allowed ]] || give_up "before: Allow was pressed, and the page still says \"$STATE\""
pass "before: Allow lets Ghostex $OLD_VERSION use the microphone"

hdiutil attach -quiet -noautoopen -readonly -mountpoint "$WORK/installer" "$INSTALLER_DMG"
BEFORE="$(main_pid)"
open "$WORK/installer/Install Ghostex.app"
sleep 5
picture close-and-install
osascript -e 'tell application "System Events" to keystroke return' >>"$REPORT/details.txt" 2>&1
wait_for_ghostex "$BEFORE" || give_up "after: Ghostex did not come back within 120 s"
if [[ "$(version)" != "$OLD_VERSION" ]]; then
	pass "after: the installer replaced $OLD_VERSION with $(version)"
else
	fail "after: Ghostex is still $OLD_VERSION"
fi
still_allowed after

# What a restart of the Mac does to Ghostex, as far as this Mac allows: every program of it ends, and macOS's own
# permission service starts afresh from what it stored.
start_again() {
	osascript -e 'tell application id "com.madda.ghostex.host" to quit' >>"$REPORT/details.txt" 2>&1 || true
	sleep 5
	launchctl list | awk 'tolower($3) ~ /ghostex|zmx/ { print $3 }' | while read -r job; do
		launchctl bootout "gui/$(id -u)/$job" >>"$REPORT/details.txt" 2>&1 || true
	done
	pkill -9 -x gxserver || true
	pkill -9 -x zmx || true
	pkill -9 -x Ghostex || true
	killall tccd 2>/dev/null || true
	sudo killall tccd 2>/dev/null || true
	sleep 3
	open "$APP"
	wait_for_ghostex ""
}
if start_again; then
	SESSIONS="$("$CLI" sessions 2>&1 || true)"
	printf '%s\n' "$SESSIONS" >>"$REPORT/details.txt"
	if grep -qw kept <<<"$SESSIONS"; then
		pass "started-again: the terminal is still listed"
	else
		fail "started-again: the terminal is gone from Ghostex"
	fi
	still_allowed started-again
else
	fail "started-again: Ghostex did not open"
fi

tccutil reset Microphone com.madda.ghostex.host >>"$REPORT/details.txt" 2>&1 || true
if start_again && open_permissions_page && [[ "$(microphone 'Not allowed')" == 'Not allowed' ]]; then
	picture control
	pass "control: with the permission taken away, Ghostex says so"
else
	fail "control: with the permission taken away, Ghostex still finds it allowed, so the lines above prove nothing"
fi

cat "$REPORT/report.txt"
exit "$FAILED"
