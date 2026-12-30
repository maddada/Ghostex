#!/bin/bash
# W1550, throwaway GitHub Mac ONLY: the real What's New window and the real Downgrade, clicked, in a signed build that isn't published.
# published 14.3.0 with terminals and chats -> the signed build -> What's New -> report -> version -> back on 14.3.0 -> forward again by its updater.
# No report can go out: the relay address is a receiver on this Mac, and the real one is blocked in /etc/hosts and checked before the first click.
HERE="$(cd "$(dirname "$0")" && pwd)"
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "only on GitHub's Mac"; exit 2; }
printf '127.0.0.1 feedback.ghostex.dev\n::1 feedback.ghostex.dev\n' | sudo tee -a /etc/hosts >/dev/null; sudo dscacheutil -flushcache; sudo killall -HUP mDNSResponder
FROM=14.3.0; TO=${NEW:?}
. "$HERE/chat-rig.sh"
. "$HERE/rig.sh"
RELAY="$W/relay"; mkdir -p "$RELAY"; nohup /usr/bin/python3 -I "$HERE/receiver.py" 58991 "$RELAY" >"$OUT/receiver.txt" 2>&1 </dev/null &
export GHOSTEX_FEEDBACK_RELAY_URL=http://127.0.0.1:58991; launchctl setenv GHOSTEX_FEEDBACK_RELAY_URL "$GHOSTEX_FEEDBACK_RELAY_URL"
curl -fsS --retry 30 --retry-delay 1 --retry-connrefused "$GHOSTEX_FEEDBACK_RELAY_URL/" >/dev/null 2>>"$OUT/receiver.txt" && ! curl -fsS -m 5 https://feedback.ghostex.dev/ >/dev/null 2>&1; r=$?
ok $r "reports go to the stand-in on this Mac, the real address is blocked"; [ $r = 0 ] || finish
mkdir -p "$S/State" "$S/Config"; cp "$HERE/seed.json" "$S/Config/native-sidebar-settings.json"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"
REQ='=identifier "com.madda.ghostex.host" and anchor apple generic and certificate leaf[subject.OU] = "KTKP595G3B"'
put() { local m="$W/mnt-$RANDOM"; mkdir -p "$m"; hdiutil attach -quiet -nobrowse -readonly -mountpoint "$m" "$1" </dev/null && rm -rf "$APP" && ditto "$m/Ghostex.app" "$APP"; hdiutil detach -quiet "$m"; }
serves() { local i; for i in $(seq 90); do cli server status --json 2>/dev/null | grep -q "\"version\": *\"$1\"" && return 0; sleep 1; done; return 1; }
alive() { local n a b r=0; : >"$W/alive"; for n in 1 2; do a=$(cat "$W/tick$n" 2>/dev/null || echo 0); sleep 2.5; b=$(cat "$W/tick$n" 2>/dev/null || echo 0); kill -0 "$(cat "$W/shell$n" 2>/dev/null)" 2>/dev/null && [ "${b:-0}" -gt "${a:-0}" ] || r=1; echo -n "terminal $n: $a -> $b; " >>"$W/alive"; done; return $r; }
sees() { eye wait "$2" "${3:-15}" >/dev/null; ok $? "$1 (\"$2\")"; }

# 1. A user's Ghostex: the published 14.3.0 with work in it
fetch $FROM; put "$W/ghostex-$FROM-arm64.dmg"; open "$APP"; ready; sleep 5; cli add-project "$PROJ" >/dev/null 2>&1; P=$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1)
for n in 1 2; do T[n]=$(newterm "Terminal $n"); sleep 3; cli send-text "${T[n]}" "echo \$\$ >$W/shell$n; i=0; while :; do i=\$((i+1)); echo tick$n-\$i; echo \$i >$W/tick$n; sleep 1; done" >/dev/null; cli send-key "${T[n]}" enter >/dev/null; done; sleep 4
chats_before; alive; ok $? "$FROM: both terminals run ($(cat "$W/alive"))"

# 2. The signed build takes its place, as an update does
NEWDMG=$(find "$RUNNER_TEMP/signed" -name "*-arm64.dmg" | head -1); [ -s "$NEWDMG" ]; ok $? "the signed build is here ($(basename "$NEWDMG"))"
osascript -e 'tell application "Ghostex" to quit' >/dev/null 2>&1; for i in $(seq 20); do [ -z "$(apid)" ] && break; sleep .5; done; put "$NEWDMG"
codesign --verify --deep --strict -R "$REQ" "$APP" 2>/dev/null; ok $? "the build has our Developer ID"
open "$APP"; ready; serves "$TO"; ok $? "it runs as $(ver)"; sleep 6; cli focus "$A" >/dev/null 2>&1; sleep 2; front; pic 1-button
sees "after the update the button is there" "What's New"

# 3. What's New
eye tap "What's New" 10 >/dev/null; sleep 2; pic 2-whats-new; sees "the window opened" "Facing issues"
eye tap "Full changelog" 5 >/dev/null; sleep 1.5; pic 3-changelog; sees "the changelog folds out in it" "Hide the full changelog"
eye tap "Downgrade" 5 exact last >/dev/null || eye tap "Downgrade" 5 last >/dev/null; sleep 2; pic 4-report; sees "Downgrade opens the report" "Report the bug and downgrade"

# 4. The report, without internet to the server first, then with it
eye type "the list of orders is empty after the update" ; sleep 1; echo busy >"$RELAY/mode"; eye tap "Send report" 5 last >/dev/null; sees "a report that can't be sent says so" "couldn't be sent" 40; pic 5-not-sent
echo ok >"$RELAY/mode"; eye tap "Try again" 5 last >/dev/null; sees "it goes out on the second try" "Report sent" 40; sleep 4; pic 6-versions
/usr/bin/python3 -I - "$RELAY" >"$OUT/reports.txt" <<'PY'
import glob, json, sys
for f in sorted(glob.glob(sys.argv[1] + "/*.json")): r = json.load(open(f)); print(f.rsplit("/", 1)[1], json.dumps(r["body"])[:1500])
PY
[ "$(ls "$RELAY" | grep -c -- '-ok.json')" = 1 ]; ok $? "the stand-in got it once"; ! grep -qE "/Users/|$(hostname -s)|Bakery" "$OUT/reports.txt"; ok $? "no folder, computer or project name in it"

# 5. The versions, then the way back
sees "the older versions are listed" "$FROM"; eye wait "safety fixes" 3 >/dev/null; ok $? "the line about safety fixes is there"
P0=$(apid); eye tap "$FROM" 5 >/dev/null; sleep 1; pic 7-picked; eye tap "Downgrade to $FROM" 8 >/dev/null; ok $? "pressed Downgrade to $FROM"; for i in 1 2 3 4; do sleep 1.5; pic "8-going-$i"; done
back() { [ "$(ver)" = "$FROM" ] && [ -n "$(apid)" ] && [ "$(apid)" != "$P0" ]; }; for i in $(seq 200); do back && break; sleep 1; [ $((i % 20)) = 0 ] && pic "8-wait-$i"; done; back; ok $? "back on $(ver), opened by itself"; back || { cp "$LG"/go-back*.log "$OUT/" 2>/dev/null; finish; }
ready; serves $FROM; ok $? "its background server is $FROM"; sleep 5; alive; ok $? "both terminals kept running ($(cat "$W/alive"))"
refs >"$OUT/sessions-after.txt"; r=$(comm -23 "$OUT/sessions-before.txt" "$OUT/sessions-after.txt" | tr '\n' ' '); [ -z "$r" ]; ok $? "all chats and terminals are there${r:+, missing: $r}"
reads "$A" | grep -q "shows the newest order first"; ok $? "the finished chat has its answer"; genuine "back on $FROM"; front; pic 9-back
B0=$(find "$S" -path "*downgrade-backups*" -name state.db | head -1); [ -n "$B0" ] && [ "$(sqlite3 "$B0" 'PRAGMA quick_check;')" = ok ]; ok $? "the data was copied before (${B0#"$S/"})"

# 6. The chats go on, and the way forward is open
chats_end; tell "$B" "Count the loaves"; b=$(loaf); sleep 8; [ "$(loaf)" -gt "$b" ]; ok $? "the chat that worked goes on when it's written in ($b -> $(loaf))"
NEWEST=$(/usr/bin/curl -fsSL https://raw.githubusercontent.com/maddada/Ghostex/main/appcast.xml | grep -oE '<sparkle:shortVersionString>[^<]+' | head -1 | cut -d'>' -f2); P0=$(apid); eye menu "$P0" "Check for Updates"; eye wait "Install Update" 60 >/dev/null; ok $? "$FROM offers the newest release again ($NEWEST)"; pic 10-forward

# 7. Forward again with $FROM's own updater, to the published release (as in update.sh)
eye tap "Install Update" 5 >/dev/null; came() { [ "$(ver)" = "$NEWEST" ] && [ -n "$(apid)" ] && [ "$(apid)" != "$P0" ]; }
for i in $(seq 200); do came && break; if eye wait "Install and Relaunch" 1 >/dev/null; then pic 11-ready; ps -axww -o pid=,ppid=,args= | grep -iE 'Autoupdate|Updater.app|Installer' | grep -v grep >"$OUT/update-helpers.txt"; eye tap "Install and Relaunch" 3 >/dev/null; sleep 4; fi; sleep 1; done; came; ok $? "its updater brought $(ver) and opened it"; came || { pic 11-stuck; finish; }
ready; serves "$NEWEST"; ok $? "the background server is $NEWEST"; sleep 8; alive; ok $? "both terminals still run, same shells ($(cat "$W/alive"))"
refs >"$OUT/sessions-end.txt"; r=$(comm -23 "$OUT/sessions-before.txt" "$OUT/sessions-end.txt" | tr '\n' ' '); [ -z "$r" ]; ok $? "all chats and terminals are there again${r:+, missing: $r}"; genuine "forward on $NEWEST"; front; pic 12-forward-again
grep -h -i '"downgrade\|"whatsNew\|goBack' "$LG"/*host-lifecycle*.log* 2>/dev/null | cut -c1-400 >"$OUT/downgrade-log.txt"
finish
