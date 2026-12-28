#!/usr/bin/env bash
set -euo pipefail

# Shows whether a permission a person gave Ghostex lives through the small Mac installer.
#
# Usage: macos-installer-permission-check.sh <older published .dmg> <installer.dmg> <report folder>
#
# For a throwaway Mac only (the trial workflow's runner). The older release comes first, because over the same version
# the installer would put back the very same app. A program in a Ghostex terminal reads Documents, macOS asks, Allow is
# pressed, the installer replaces Ghostex, and the same read has to work without a question. Desktop, which nobody
# allowed, has to bring the question up again: without that, "no question" would prove nothing.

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
MARKER="ghostex-permission-check.txt"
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
	who_is_responsible
	log show --last 10m --style compact --info --predicate 'subsystem == "com.apple.TCC"' 2>/dev/null |
		grep -iE 'ghostex|zmx|gxserver|SystemPolicyD(ocuments|esktop)' | cut -c1-600 | tail -400 >"$REPORT/permissions-macos-log.txt" || true
	sqlite3 "$HOME/Library/Application Support/com.apple.TCC/TCC.db" \
		"select service, client, client_type, auth_value, hex(csreq) from access where client like '%ghostex%'" \
		>"$REPORT/permissions-macos-stored.txt" 2>&1 || true
	hdiutil detach -quiet -force "$WORK/older" 2>/dev/null || true
	hdiutil detach -quiet -force "$WORK/installer" 2>/dev/null || true
	rm -rf "$WORK"
}
trap cleanup EXIT

version() { /usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist"; }
main_pid() { pgrep -xo Ghostex || true; }

# Waits for a Ghostex with another pid than $1 whose own server answers. The command line would start a server itself,
# and that one would belong to this script's bash, which GitHub lets read everything. So it is asked only once the app's
# server runs.
wait_for_ghostex() {
	local before="$1" started=$SECONDS pid
	while ((SECONDS - started < 120)); do
		pid="$(main_pid)"
		if [[ -n "$pid" && "$pid" != "$before" ]] && pgrep -xq gxserver && sleep 3 &&
			"$CLI" sessions >>"$REPORT/details.txt" 2>&1; then
			who_is_responsible
			sleep 5
			return 0
		fi
		sleep 1
	done
	return 1
}

# Which program macOS holds responsible for Ghostex, its server and its terminals.
who_is_responsible() {
	local pid
	date +%T >>"$REPORT/responsible.txt"
	for pid in $(pgrep -x 'Ghostex|gxserver|zmx' || true); do
		ps -o pid=,ppid=,command= -p "$pid" | cut -c1-240 >>"$REPORT/responsible.txt" || true
		sudo launchctl procinfo "$pid" 2>/dev/null | grep -iE 'responsible' >>"$REPORT/responsible.txt" || true
	done
}

# Finds macOS's permission question. With a button's name it presses that button too, and says what the question was.
question() {
	osascript -l JavaScript - "${1:-}" 2>>"$REPORT/details.txt" <<'JS'
function run(argv) {
	const events = Application('System Events')
	for (const name of ['UserNotificationCenter', 'CoreServicesUIAgent', 'tccd']) {
		const found = events.processes.whose({ name })
		for (let i = 0; i < found.length; i++) {
			for (const window of found[i].windows()) {
				const left = window.uiElements()
				const texts = []
				const buttons = {}
				while (left.length) {
					const part = left.shift()
					const role = part.role()
					if (role === 'AXStaticText') texts.push(part.value())
					if (role === 'AXButton') buttons[part.name() || part.title()] = part
					try { left.push(...part.uiElements()) } catch (err) {}
				}
				if (!('Allow' in buttons)) continue
				if (argv[0]) {
					const at = buttons[argv[0]].position()
					const size = buttons[argv[0]].size()
					console.log(argv[0] + ' is at ' + (at[0] + size[0] / 2) + ',' + (at[1] + size[1] / 2))
					buttons[argv[0]].actions.byName('AXPress').perform()
				}
				return texts.join(' / ')
			}
		}
	}
	return ''
}
JS
}

# Reads folder $3 in the Ghostex terminal $2 and waits for the answer or a question from macOS: "read", "question: …",
# "refused" or "nothing".
read_folder() {
	local step="$1" session="$2" folder="$3" started=$SECONDS text
	"$CLI" send-text "$session" "ls ~/$folder >'$WORK/$step.txt' 2>&1; echo \$? >'$WORK/$step.code'" >>"$REPORT/details.txt" 2>&1
	"$CLI" send-enter "$session" >>"$REPORT/details.txt" 2>&1
	while ((SECONDS - started < 25)); do
		if [[ -s "$WORK/$step.code" ]]; then
			if grep -qxF "$MARKER" "$WORK/$step.txt"; then echo read; else echo refused; fi
			cat "$WORK/$step.txt" >>"$REPORT/details.txt"
			return 0
		fi
		text="$(question || true)"
		if [[ -n "$text" ]]; then
			echo "question: $text"
			return 0
		fi
		sleep 1
	done
	echo nothing
}

new_terminal() {
	"$CLI" create-session "$1" --no-project --start --cwd "$WORK/project" >>"$REPORT/details.txt" 2>&1
	sleep 4
}

# $1 step, $2 terminal, $3 what it shows
still_allowed() {
	local answer
	answer="$(read_folder "$1" "$2" Documents)"
	picture "$1"
	if [[ "$answer" == read ]]; then pass "$3"; else fail "$3 (macOS: $answer)"; fi
}

sw_vers | tee -a "$REPORT/details.txt"
touch "$HOME/Documents/$MARKER" "$HOME/Desktop/$MARKER"

hdiutil attach -quiet -nobrowse -readonly -mountpoint "$WORK/older" "$OLDER"
rm -rf "$APP"
ditto "$WORK/older/Ghostex.app" "$APP"
open "$APP"
wait_for_ghostex "" || give_up "before: the older Ghostex did not open"
OLD_VERSION="$(version)"
new_terminal before
ANSWER="$(read_folder first-read before Documents)"
picture first-question
[[ "$ANSWER" == question:* ]] || give_up "before: macOS did not ask about Documents (it said: $ANSWER)"
pass "before: Ghostex $OLD_VERSION reads Documents, and macOS asks: ${ANSWER#question: }"
question Allow >>"$REPORT/details.txt" 2>&1 || true
sleep 3
picture first-question-answered
[[ "$(cat "$WORK/first-read.code" 2>/dev/null || true)" == 0 ]] || give_up "before: Allow could not be pressed"
pass "before: Allow lets it read Documents"

hdiutil attach -quiet -noautoopen -readonly -mountpoint "$WORK/installer" "$INSTALLER_DMG"
BEFORE="$(main_pid)"
open "$WORK/installer/Install Ghostex.app"
sleep 5
picture close-and-install
osascript -e 'tell application "System Events" to keystroke return' >>"$REPORT/details.txt" 2>&1
wait_for_ghostex "$BEFORE" || give_up "after: Ghostex did not come back within 120 s"
NEW_VERSION="$(version)"
if [[ "$NEW_VERSION" != "$OLD_VERSION" ]]; then
	pass "after: the installer replaced $OLD_VERSION with $NEW_VERSION"
else
	fail "after: Ghostex is still $OLD_VERSION"
fi
still_allowed after-open-terminal before "after: a terminal that stayed open reads Documents without a question"
new_terminal after
still_allowed after-new-terminal after "after: a new terminal reads Documents without a question"

# What a restart of the Mac does to Ghostex, as far as this Mac allows: every program of it ends, and macOS's own
# permission service starts afresh from what it stored.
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
ps -axo pid,command | grep -iE 'zmx|gxserver|Ghostex.app' | grep -v grep >>"$REPORT/details.txt" || true
open "$APP"
if wait_for_ghostex ""; then
	SESSIONS="$("$CLI" sessions 2>&1 || true)"
	printf '%s\n' "$SESSIONS" >>"$REPORT/details.txt"
	if grep -qw before <<<"$SESSIONS" && grep -qw after <<<"$SESSIONS"; then
		pass "started again: both terminals are still listed"
	else
		fail "started again: a terminal is missing from Ghostex"
	fi
	new_terminal again
	still_allowed started-again again "started again: reads Documents without a question"
	ANSWER="$(read_folder control again Desktop)"
	picture control-question
	if [[ "$ANSWER" == question:* ]]; then
		pass "control: macOS still asks about Desktop, which nobody allowed: ${ANSWER#question: }"
	else
		fail "control: macOS did not ask about Desktop, so the lines above prove nothing (it said: $ANSWER)"
	fi
else
	fail "started again: Ghostex did not open"
fi

cat "$REPORT/report.txt"
exit "$FAILED"
