#!/bin/bash
# try.sh start|update   on GitHub's throwaway Mac: the real signed apps in the normal folders. No secret, nothing published
set -uo pipefail
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "only on GitHub's Mac: it uses and empties the normal folders"; exit 2; }
HERE="$(cd "$(dirname "$0")" && pwd)"; W="$RUNNER_TEMP/w14"; OUT="$W/out"; APP=/Applications/Ghostex.app; S="$HOME/Library/Application Support/Ghostex"; LG="$HOME/Library/Logs/Ghostex"; bad=0; mkdir -p "$OUT" "$W/apps"
say() { echo "$*" | tee -a "$OUT/report.txt"; }; ok() { if [ "$1" = 0 ]; then say "PASS  $2"; else say "FAIL  $2"; bad=1; fi; }
now() { /usr/bin/python3 -c 'import time;print(time.time())'; }; since() { /usr/bin/python3 -c "print('%.2f' % ($2 - $1))"; }
cli() { "$APP/Contents/Resources/Web/gxserver/bin/ghostex" "$@"; }
[ ! -e "$APP" ] || { say "STOP: there is a Ghostex on this Mac already"; exit 1; }
cat "$W/commit.txt" >>"$OUT/report.txt"; say "macOS $(sw_vers -productVersion) $(uname -m), $(sysctl -n hw.ncpu) cores"
for x in GHOSTEX_TELEMETRY_DISABLED=1 GHOSTEX_AGENT_SKILLS_REMOTE=off GHOSTEX_CRASH_REPORT_DRY_RUN=1; do export "$x"; launchctl setenv "${x%%=*}" "${x#*=}"; done
xcrun swiftc -O -o "$W/windows" "$HERE/windows.swift" 2>&1 | grep error
unpack() { local d; d=$(find "$W/$1" -name '*.dmg' | head -1); hdiutil attach -quiet -nobrowse -readonly -mountpoint "$W/mnt" "$d" </dev/null; ditto "$W/mnt/Ghostex.app" "$W/apps/$1.app"; hdiutil detach -quiet "$W/mnt"; say "$1: $(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$W/apps/$1.app/Contents/Info.plist"), $(basename "$d")"; }
unpack old; unpack new
apid() { pgrep -f "^$APP/Contents/MacOS/" | head -1; }
down() { local p i; p=$(apid); [ -z "$p" ] || { kill "$p"; for i in $(seq 60); do kill -0 "$p" 2>/dev/null || break; sleep .25; done; }; }
place() { [ ! -e "$APP" ] || mv "$APP" "$W/apps/$(cat "$W/placed").app"; mv "$W/apps/$1.app" "$APP"; echo "$1" >"$W/placed"; }
listening() { lsof -nP -iTCP:58744 -sTCP:LISTEN -t 2>/dev/null | sort -u; }
servers() { ps -axo pid=,ppid=,args= | grep -E '/gxserver( |$)' | grep -v grep; }
field() { cli server status --json 2>/dev/null | /usr/bin/python3 -c "import json,sys;print(json.load(sys.stdin).get('health',{}).get('$1',''))" 2>/dev/null; }

if [ "$1" = start ]; then
	# no part is downloaded in either version, so the line is the same for both
	launchctl setenv GHOSTEX_ON_DEMAND_BASE_URL https://localhost:9
	empty() { down; [ ! -e "$APP" ] || cli server stop-all >/dev/null 2>&1; launchctl list | awk 'tolower($3) ~ /ghostex|gxserver/ {print $3}' | while read -r l; do launchctl bootout "gui/$(id -u)/$l" 2>/dev/null; done; sleep 1; pkill -f "$APP/Contents/" ; pkill -x gxserver; sleep 1
		rm -rf "$S" "$LG" "$HOME/Library/Caches/Ghostex" "$HOME/.ghostex" "$HOME/.config/ghostex" "$HOME/.local/share/ghostex" "$HOME/.local/state/ghostex" "$HOME"/Library/LaunchAgents/*[gG]hostex* 2>/dev/null; }
	i=0; for v in new old old new new old; do i=$((i + 1)); empty; [ -z "$(listening)" ] && [ ! -e "$S" ]; ok $? "1 start $i: nothing answers and the home is empty before it"; place $v; sleep 2
		t0=$(now); open "$APP"; if t1=$(/usr/bin/python3 -I "$HERE/answer.py" 60); then say "      TIME start $i $v: the server answers after $(since "$t0" "$t1") s (version $(field version))"; else ok 1 "1 start $i $v: no answer in 60 s"; fi
		sleep 6; [ "$(listening | wc -l | tr -d ' ')" = 1 ] && [ -n "$(apid)" ]; ok $? "1 start $i $v: app open, one server listening"; cp -R "$LG" "$OUT/logs-$i-$v" 2>/dev/null; [ $i -gt 2 ] || screencapture -x "$OUT/start-$i-$v.png"
	done; empty
	for v in old new; do say "MIDDLE of three, $v: $(grep "TIME start . $v" "$OUT/report.txt" | grep -oE 'after [0-9.]+' | cut -d' ' -f2 | sort -n | sed -n 2p) s"; done
else
	# 4. signatures, before anything runs
	for v in old new; do a="$W/apps/$v.app"; d=$(find "$W/$v" -name '*.dmg' | head -1); { echo "== $v"; for c in "codesign --verify --deep --strict --verbose=2" "spctl -a -vv" "xcrun stapler validate" "codesign -dvvv"; do echo "\$ $c app"; $c "$a" 2>&1; echo "rc $?"; done; for c in "codesign --verify --verbose=2" "spctl -a -t open --context context:primary-signature -vv" "xcrun stapler validate"; do echo "\$ $c dmg"; $c "$d" 2>&1; echo "rc $?"; done; } >"$OUT/signatures-$v.txt"
		codesign --verify --deep --strict "$a" 2>/dev/null; ok $? "4 $v app: codesign holds"; x=$(spctl -a -vv "$a" 2>&1); [[ "$x" == *accepted* && "$x" == *"Notarized Developer ID"* ]]; ok $? "4 $v app: macOS accepts it, notarized (spctl)"; say "      $v app: ticket stapled inside the app itself: $(xcrun stapler validate "$a" >/dev/null 2>&1 && echo yes || echo no)"
		say "      $v dmg: a signature of its own: $(codesign --verify "$d" 2>/dev/null && echo yes || echo no), spctl: $(spctl -a -t open --context context:primary-signature -vv "$d" 2>&1 | tr "\n" " " | sed "s|.*dmg: ||")"; xcrun stapler validate "$d" >/dev/null 2>&1; ok $? "4 $v dmg: ticket stapled"; done
	# 2. 14.3.0 with two terminals, then the new one in its place
	mkdir -p "$S/State" "$W/Bakery"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"
	( while :; do "$W/windows" | grep -vE '^Ghostex( Tray)?\|' | sed "s/^/$(date +%T) /"; sleep 1; done >"$OUT/foreign-windows.txt" ) & watch=$!
	place old; open "$APP"; for i in $(seq 80); do cli projects >/dev/null 2>&1 && break; sleep .5; done; sleep 5; cli add-project "$W/Bakery" >/dev/null 2>&1; P=$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1)
	for n in 1 2; do T[n]=$(cli create-session "Terminal $n" --project-id "$P" --start --json | grep -oE '"globalRef": *"[^"]*"' | tail -1 | cut -d'"' -f4); sleep 3; cli send-text "${T[n]}" "echo \$\$ >$W/shell$n; i=0; while :; do i=\$((i+1)); echo tick$n-\$i; echo \$i >$W/tick$n; sleep 1; done" >/dev/null; cli send-key "${T[n]}" enter >/dev/null; done; sleep 4
	alive() { local n a b r=0; for n in 1 2; do a=$(cat "$W/tick$n" 2>/dev/null || echo 0); sleep 2.5; b=$(cat "$W/tick$n" 2>/dev/null || echo 0); kill -0 "$(cat "$W/shell$n" 2>/dev/null)" 2>/dev/null && [ "$b" -gt "$a" ] && cli read-text "${T[n]}" 2>/dev/null | grep -q "tick$n-" || r=1; echo -n "terminal $n: $a -> $b; " >>"$W/alive"; done; return $r; }
	one() { [ "$(listening | wc -l | tr -d ' ')" = 1 ] && [ "$(servers | wc -l | tr -d ' ')" = 1 ]; }
	: >"$W/alive"; alive; ok $? "2 14.3.0: both terminals run ($(cat "$W/alive"))"; one; ok $? "2 14.3.0: exactly one server"; servers >"$OUT/servers-old.txt"; o=$(field pid); say "      server $(field version)"; screencapture -x "$OUT/update-1-old.png"
	say "      Keychain entries of Ghostex: $(security dump-keychain 2>/dev/null | grep -ciE '"svce".*ghostex')"
	say "      the new app opens at $(date +%T)"; down; place new; t0=$(now); open "$APP"; v=; for i in $(seq 240); do v=$(field version); [ "$v" = 15.0.0 ] && break; sleep .2; done; t1=$(now); [ "$v" = 15.0.0 ]; ok $? "2 the new version's server answers, $(since "$t0" "$t1") s after opening the app"
	sleep 8; [ "$(field pid)" != "$o" ] && ! kill -0 "$o" 2>/dev/null; ok $? "2 the old server is gone"; servers >"$OUT/servers-new.txt"; one; ok $? "2 exactly one server ($(servers | wc -l | tr -d ' ') running, $(listening | wc -l | tr -d ' ') listening)"
	: >"$W/alive"; alive; ok $? "2 both terminals go on, same shells ($(cat "$W/alive"))"; [ -n "$(apid)" ]; ok $? "2 the app is open"; screencapture -x "$OUT/update-2-new.png"
	# 3. three restarts
	for i in 1 2 3; do o=$(field pid); t0=$(now); r=$(cli server restart 2>&1); rc=$?; t1=$(now); p=$(field pid); [ $rc = 0 ] && [ -n "$p" ] && [ "$p" != "$o" ]; ok $? "3 restart $i: $(since "$t0" "$t1") s, code $rc, $(tail -1 <<<"$r" | cut -c1-120)"; sleep 5; one; ok $? "3 restart $i: exactly one server"; : >"$W/alive"; alive; ok $? "3 restart $i: both terminals go on ($(cat "$W/alive"))"; done
	sleep 3; screencapture -x "$OUT/update-3-restarts.png"; kill $watch
	x=$(cut -d' ' -f2- "$OUT/foreign-windows.txt" | sort | uniq -c | sort -rn); [ -z "$x" ]; ok $? "2 no window of macOS or another program came up (foreign-windows.txt): $(tr '\n' ';' <<<"$x" | cut -c1-300)"
	log show --last 6m --style compact --predicate '(process == "tccd" AND (eventMessage CONTAINS[c] "prompt" OR eventMessage CONTAINS "AUTHREQ_ATTRIBUTION")) OR process == "SecurityAgent"' 2>/dev/null | grep -iE "ghostex|SecurityAgent" | cut -c1-1400 >"$OUT/macos-questions-log.txt"; say "      macOS's own log lines about questions: $(wc -l <"$OUT/macos-questions-log.txt" | tr -d ' ')"
	cp -R "$LG" "$OUT/logs" 2>/dev/null; down
fi
say "crash reports: $(ls "$HOME/Library/Logs/DiagnosticReports" 2>/dev/null | grep -ciE 'ghostex|gxserver')"
[ "$bad" = 0 ] && say "ALL PASSED" || say "NOT PASSED"; exit "$bad"
