#!/bin/bash
# W1550, throwaway GitHub Mac ONLY: What's New opening by itself, and Ghostex's own update window in place of Sparkle's release notes.
# published 14.3.0 -> the signed, unpublished build of 15.0.2 -> its own updater -> the published 15.0.2.
# So that it finds an update, this Mac's settings name test-feed.xml from this branch: the published, signed 15.0.2 under the number 15.0.3.
HERE="$(cd "$(dirname "$0")" && pwd)"
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "only on GitHub's Mac"; exit 2; }
printf '127.0.0.1 feedback.ghostex.dev\n::1 feedback.ghostex.dev\n' | sudo tee -a /etc/hosts >/dev/null; sudo dscacheutil -flushcache; sudo killall -HUP mDNSResponder
FROM=14.3.0; TO=${NEW:?}
. "$HERE/rig.sh"
mkdir -p "$S/State" "$S/Config"; cp "$HERE/seed.json" "$S/Config/native-sidebar-settings.json"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"
REQ='=identifier "com.madda.ghostex.host" and anchor apple generic and certificate leaf[subject.OU] = "KTKP595G3B"'
put() { local m="$W/mnt-$RANDOM"; mkdir -p "$m"; hdiutil attach -quiet -nobrowse -readonly -mountpoint "$m" "$1" </dev/null && rm -rf "$APP" && ditto "$m/Ghostex.app" "$APP"; hdiutil detach -quiet "$m"; }
serves() { local i; for i in $(seq 90); do cli server status --json 2>/dev/null | grep -q "\"version\": *\"$1\"" && return 0; sleep 1; done; return 1; }
alive() { local a b; a=$(cat "$W/tick" 2>/dev/null || echo 0); sleep 2.5; b=$(cat "$W/tick" 2>/dev/null || echo 0); echo "$a -> $b" >"$W/alive"; kill -0 "$(cat "$W/shell" 2>/dev/null)" 2>/dev/null && [ "${b:-0}" -gt "${a:-0}" ]; }
sees() { eye wait "$2" "${3:-15}" >/dev/null; ok $? "$1 (\"$2\")"; }
gone() { sleep 1.5; ! eye wait "$2" 2 >/dev/null; ok $? "$1"; }
# the sidebar's card has a Dismiss too, so this presses the one in line with "Facing issues?"
beside() { awk -v w="$1" -v t="$2" 'index($0, w) { y = $2; seen = 1 } index($0, t) && !index($0, w) { n++; X[n] = $1; Y[n] = $2 } END { if (seen) for (i = 1; i <= n; i++) if (Y[i] - y < 13 && y - Y[i] < 13) { print X[i], Y[i]; exit } }'; }
dismiss() { local at; at=$(eye see 2 | beside "Facing issues" Dismiss); [ -n "$at" ] || at=$(eye see 3 | beside "Facing issues" Dismiss); [ -n "$at" ] && eye click $at; }
# What's New opens by itself in Flow only
flow() { /usr/bin/python3 -I -c 'import json, sys
for p, new in ((sys.argv[1], dict(islandsEnabled=True, flowOpensWindows=True)), (sys.argv[2], dict(islands=dict(on=True)))):
    d = json.load(open(p)); d.update(new); json.dump(d, open(p, "w"))' "$S/Config/native-sidebar-settings.json" "$S/State/gpui-workspace-shell-state.json"; }
check() { eye menu "$(apid)" "Check for Updates"; }
NEWEST=15.0.3; FEED="https://raw.githubusercontent.com/maddada/Ghostex/$GITHUB_SHA/tooling/w14-real/test-feed.xml"
/usr/bin/curl -fsSL "$FEED" | grep -q 150003; ok $? "the test feed is there"
print() { shasum -a 256 "$APP/Contents/MacOS/"* 2>/dev/null | shasum -a 256 | cut -c1-16; }

# 1. A user's Ghostex, then this build in its place
fetch $FROM; put "$W/ghostex-$FROM-arm64.dmg"; open "$APP"; ready; sleep 5; cli add-project "$PROJ" >/dev/null 2>&1; P=$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1)
T=$(newterm "Terminal"); sleep 3; cli send-text "$T" "echo \$\$ >$W/shell; i=0; while :; do i=\$((i+1)); echo \$i >$W/tick; sleep 1; done" >/dev/null; cli send-key "$T" enter >/dev/null; sleep 3; alive; ok $? "$FROM: the terminal runs ($(cat "$W/alive"))"
osascript -e 'tell application "Ghostex" to quit' >/dev/null 2>&1; for i in $(seq 20); do [ -z "$(apid)" ] && break; sleep .5; done
put "$(find "$RUNNER_TEMP/signed" -name "*-arm64.dmg" | head -1)"; codesign --verify --deep --strict -R "$REQ" "$APP" 2>/dev/null; ok $? "the build has our Developer ID"
[ "$(ver)" = "$TO" ]; ok $? "it calls itself $(ver)"; MINE=$(print); flow; ok $? "Flow is on"; defaults write com.madda.ghostex.host SUFeedURL "$FEED"

# 2. What's New opens by itself, once
open "$APP"; ready; serves "$TO"; ok $? "it runs"; sleep 6; pic 0-untouched; front; gone "it shows Flow, not Classic" "Check out Flow mode"; sees "What's New opened by itself" "Facing issues" 30; pic 1-by-itself
dismiss; ok $? "Dismiss is there"; gone "Dismiss closes it" "Facing issues"; pic 2-dismissed
osascript -e 'tell application "Ghostex" to quit' >/dev/null 2>&1; for i in $(seq 20); do [ -z "$(apid)" ] && break; sleep .5; done; open "$APP"; ready; sleep 12; front; gone "it stays away at the next start" "Facing issues"; pic 3-next-start

# 3. The user's check: our window, not Sparkle's
check; sees "a check opens Ghostex's window" "A Ghostex update is available" 60; pic 4-window; sees "with the new version" "Version $NEWEST" 5; sees "with the plain words, as this version has no notice" "improvements and fixes" 10
gone "Sparkle's window isn't there" "Install Update"; gone "nor its checking window" "Checking for updates"
eye tap "Cancel" 5 >/dev/null; gone "Cancel closes it" "A Ghostex update is available"; [ "$(print)" = "$MINE" ]; ok $? "nothing was installed"
check; sees "the next check opens it again" "A Ghostex update is available" 30; pic 5-again

# 4. Download, Sparkle's own question, the new version
P0=$(apid); eye tap "Download update" 5 last >/dev/null; sleep 1; pic 6-downloading
came() { [ "$(print)" != "$MINE" ] && [ "$(ver)" = "$TO" ] && [ -n "$(apid)" ] && [ "$(apid)" != "$P0" ]; }
eye wait "Install and Relaunch" 240 >/dev/null; ok $? "Sparkle downloads it and asks to install"; pic 7-ready; [ "$(print)" = "$MINE" ]; ok $? "it waits for the click"; gone "our window doesn't come a second time" "A Ghostex update is available"
eye tap "Install and Relaunch" 5 >/dev/null; for i in $(seq 120); do came && break; sleep 1; done; came; ok $? "the update brought the published $(ver) and opened it"; came || { pic 8-stuck; finish; }
ready; defaults delete com.madda.ghostex.host SUFeedURL; serves "$TO"; ok $? "the background server is $TO"; sleep 6; alive; ok $? "the terminal still runs, same shell ($(cat "$W/alive"))"; genuine "on the published $TO"; front; pic 8-new
finish
