#!/bin/bash
# W1550 for #3410, throwaway GitHub Mac ONLY: an update is downloaded and waits for "Install and Relaunch"; the user goes back to an older version instead.
# Then the older version has to run, Sparkle's installer has to be gone, and quitting must not bring the waiting update after all.
# As in update_window_try.sh this Mac's settings name test-feed.xml. No report can go out: a receiver on this Mac takes it, the real address is blocked.
HERE="$(cd "$(dirname "$0")" && pwd)"
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "only on GitHub's Mac"; exit 2; }
printf '127.0.0.1 feedback.ghostex.dev\n::1 feedback.ghostex.dev\n' | sudo tee -a /etc/hosts >/dev/null; sudo dscacheutil -flushcache; sudo killall -HUP mDNSResponder
FROM=14.3.0; TO=${NEW:?}
. "$HERE/rig.sh"
RELAY="$W/relay"; mkdir -p "$RELAY"; nohup /usr/bin/python3 -I "$HERE/receiver.py" 58991 "$RELAY" >"$OUT/receiver.txt" 2>&1 </dev/null &
export GHOSTEX_FEEDBACK_RELAY_URL=http://127.0.0.1:58991; launchctl setenv GHOSTEX_FEEDBACK_RELAY_URL "$GHOSTEX_FEEDBACK_RELAY_URL"
curl -fsS --retry 30 --retry-delay 1 --retry-connrefused "$GHOSTEX_FEEDBACK_RELAY_URL/" >/dev/null 2>>"$OUT/receiver.txt" && ! curl -fsS -m 5 https://feedback.ghostex.dev/ >/dev/null 2>&1; r=$?
ok $r "reports go to the stand-in on this Mac, the real address is blocked"; [ $r = 0 ] || finish
mkdir -p "$S/State" "$S/Config"; cp "$HERE/seed.json" "$S/Config/native-sidebar-settings.json"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"
REQ='=identifier "com.madda.ghostex.host" and anchor apple generic and certificate leaf[subject.OU] = "KTKP595G3B"'
put() { local m="$W/mnt-$RANDOM"; mkdir -p "$m"; hdiutil attach -quiet -nobrowse -readonly -mountpoint "$m" "$1" </dev/null && rm -rf "$APP" && ditto "$m/Ghostex.app" "$APP"; hdiutil detach -quiet "$m"; }
serves() { local i; for i in $(seq 90); do cli server status --json 2>/dev/null | grep -q "\"version\": *\"$1\"" && return 0; sleep 1; done; return 1; }
alive() { local a b; a=$(cat "$W/tick" 2>/dev/null || echo 0); sleep 2.5; b=$(cat "$W/tick" 2>/dev/null || echo 0); echo "$a -> $b" >"$W/alive"; kill -0 "$(cat "$W/shell" 2>/dev/null)" 2>/dev/null && [ "${b:-0}" -gt "${a:-0}" ]; }
sees() { eye wait "$2" "${3:-15}" >/dev/null; ok $? "$1 (\"$2\")"; }
print() { shasum -a 256 "$APP/Contents/MacOS/"* 2>/dev/null | shasum -a 256 | cut -c1-16; }
NEWEST=15.0.3; FEED="https://raw.githubusercontent.com/maddada/Ghostex/$GITHUB_SHA/tooling/w14-real/test-feed.xml"
helpers() { ps -axww -o pid=,args= | grep -E 'Sparkle\.framework/.*(Autoupdate|Installer)|org\.sparkle-project\.Sparkle/' | grep -v grep; }
quit() { osascript -e 'tell application "Ghostex" to quit' >/dev/null 2>&1; local i; for i in $(seq 40); do [ -z "$(apid)" ] && return 0; sleep .5; done; return 1; }

# 1. The published 14.3.0 with a terminal, then the signed build in its place
fetch $FROM; put "$W/ghostex-$FROM-arm64.dmg"; OLD=$(print); open "$APP"; ready; sleep 5; cli add-project "$PROJ" >/dev/null 2>&1; P=$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1)
T=$(newterm "Terminal"); sleep 3; cli send-text "$T" "echo \$\$ >$W/shell; i=0; while :; do i=\$((i+1)); echo \$i >$W/tick; sleep 1; done" >/dev/null; cli send-key "$T" enter >/dev/null; sleep 3; alive; ok $? "$FROM: the terminal runs ($(cat "$W/alive"))"
quit; put "$(find "$RUNNER_TEMP/signed" -name "*-arm64.dmg" | head -1)"; codesign --verify --deep --strict -R "$REQ" "$APP" 2>/dev/null; ok $? "the build has our Developer ID"
MINE=$(print); defaults write com.madda.ghostex.host SUFeedURL "$FEED"; open "$APP"; ready; serves "$TO"; ok $? "it runs as $(ver)"; sleep 6; front; pic 1-start

# 2. The update downloads and waits; nobody presses Install and Relaunch
eye menu "$(apid)" "Check for Updates"; sees "Ghostex's window offers the update" "A Ghostex update is available" 60; eye tap "Download update" 5 last >/dev/null
eye wait "Install and Relaunch" 240 >/dev/null; ok $? "it is downloaded and asks to install"; pic 2-waits; helpers >"$OUT/helpers-waiting.txt"; [ -s "$OUT/helpers-waiting.txt" ]; ok $? "Sparkle's installer waits ($(wc -l <"$OUT/helpers-waiting.txt" | tr -d ' ') processes)"

# 3. Back to $FROM instead
eye tap "What's New" 10 >/dev/null; sees "What's New opened" "Facing issues"; eye tap "Downgrade" 5 exact last >/dev/null || eye tap "Downgrade" 5 last >/dev/null; sees "Downgrade opens the report" "Report the bug and downgrade"
eye type "the list of orders is empty after the update"; sleep 1; eye tap "Send report" 5 last >/dev/null; sees "the report went to the stand-in" "Report sent" 40; sleep 4; pic 3-versions
P0=$(apid); eye tap "$FROM" 5 >/dev/null; sleep 1; eye tap "Downgrade to $FROM" 8 >/dev/null; ok $? "pressed Downgrade to $FROM"; sleep 2; pic 4-going
back() { [ "$(ver)" = "$FROM" ] && [ -n "$(apid)" ] && [ "$(apid)" != "$P0" ]; }; for i in $(seq 200); do back && break; sleep 1; [ $((i % 20)) = 0 ] && pic "4-wait-$i"; done; back; ok $? "back on $(ver), opened by itself"; back || { cp "$LG"/go-back*.log "$OUT/" 2>/dev/null; helpers >"$OUT/helpers-stuck.txt"; finish; }
defaults delete com.madda.ghostex.host SUFeedURL

# 4. The waiting update is gone for good
ready; serves $FROM; ok $? "its background server is $FROM"; sleep 10; helpers >"$OUT/helpers-back.txt"; [ ! -s "$OUT/helpers-back.txt" ]; ok $? "Sparkle's installer is gone"; [ "$(print)" = "$OLD" ]; ok $? "it is the published $FROM"; front; pic 5-back
quit; ok $? "it quits"; sleep 25; [ "$(print)" = "$OLD" ]; ok $? "25 seconds after quitting it is still $(ver)"; [ -z "$(apid)" ]; ok $? "nothing opened it by itself"
open "$APP"; ready; serves $FROM; ok $? "opened again: the server is $FROM"; sleep 8; [ "$(ver)" = "$FROM" ] && [ "$(print)" = "$OLD" ]; ok $? "opened again: still $(ver)"; helpers >"$OUT/helpers-again.txt"; [ ! -s "$OUT/helpers-again.txt" ]; ok $? "still no installer"
alive; ok $? "the terminal still runs, same shell ($(cat "$W/alive"))"; genuine "back on $FROM"; front; pic 6-again
finish
