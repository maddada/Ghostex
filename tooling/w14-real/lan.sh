#!/bin/bash
# lan.sh   what Ghostex (published TO) says when macOS gives "no route to host" for another computer. FROM=route: a public example address with a reject route, no question from macOS. FROM=standing: the Mac's own gateway; macOS's question may come and is NEVER answered, neither Allow nor Don't Allow
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/chat-rig.sh"; . "$HERE/rig.sh"; mkdir -p "$S/State" "$S/Config"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"
if [ "$FROM" = route ]; then GW=203.0.113.9; sudo -n route -n add -host $GW 127.0.0.1 -reject >/dev/null; else GW=$(route -n get default | awk '/gateway/{print $2}'); fi
say "      the other computer: $GW; ssh from outside Ghostex: $(ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=no baker@$GW true 2>&1 | tail -1 | cut -c1-140)"
python3 - "$HERE/seed.json" "$S/Config/native-sidebar-settings.json" "$GW" <<'P'
import json,sys
d=json.load(open(sys.argv[1])); d["remoteMachines"]=[{"id":"remote-kitchen","name":"Kitchen","sshHost":sys.argv[3],"sshUser":"baker"}]; json.dump(d,open(sys.argv[2],"w"))
P
fetch "$TO"; hdiutil attach -quiet -nobrowse -readonly -mountpoint "$W/mnt" "$W/ghostex-$TO-arm64.dmg" </dev/null; ditto "$W/mnt/Ghostex.app" "$APP"; hdiutil detach -quiet "$W/mnt"
asked() { eye prompts | grep UserNotificationCenter | tail -1; }
stands() { if [ -n "$(asked)" ]; then say "      $1: macOS's question stands, not answered"; pic "$1-question"; else say "      $1: no question from macOS"; fi; }
open "$APP"; ready; sleep 4; cli add-project "$PROJ" >/dev/null 2>&1; P=$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1)
cli computers >"$OUT/computers-0.txt" 2>&1; sleep 12; stands 1-start
sleep 12; cli computers >"$OUT/computers-1.txt" 2>&1; pic 2-after-answer
# asked again by hand, as a person would
cli computers reconnect Kitchen >"$OUT/connect.txt" 2>&1; sleep 8; stands 3-reconnect; pic 3-connect; cli computers >"$OUT/computers-2.txt" 2>&1
open "ghostex://settings/remote" >/dev/null 2>&1; sleep 4; pic 4-settings; eye see 3 | cut -d' ' -f3- >"$OUT/4-settings.txt"
grep -iE "ssh|remote" "$S/State/logs/"*lifecycle* "$S"/Logs/*lifecycle* 2>/dev/null | cut -c1-400 | tail -30 >"$OUT/remote-log.txt"
t=$(newterm Shell); sleep 3; cli send-text "$t" "nc -vz -G 5 $GW 53; nc -vz -G 5 $GW 22" >/dev/null; cli send-key "$t" enter >/dev/null; sleep 7; pic 5-terminal; stands 5-terminal; cli send-text "$t" "nc -vz -G 5 $GW 53; nc -vz -G 5 $GW 22" >/dev/null; cli send-key "$t" enter >/dev/null; sleep 6; cli read-text "$t" 2>/dev/null | grep -v '^ *$' | tail -12 >"$OUT/terminal.txt"; pic 6-terminal
browser "with the question or error there"
log show --last 5m --style compact --info --predicate 'eventMessage CONTAINS[c] "local network" OR eventMessage CONTAINS[c] "LocalNetwork"' 2>/dev/null | grep -aE "blocked|prompting|preference" | cut -c1-260 >"$OUT/log-network.txt"
for f in computers-1 connect computers-2 terminal remote-log; do say "== $f"; head -14 "$OUT/$f.txt" | cut -c1-260 | tee -a "$OUT/report.txt"; done
finish
