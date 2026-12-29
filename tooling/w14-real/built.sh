#!/bin/bash
# built.sh   the published TO with the programs of the compile try inside (signed only locally): is AsyncDns off by itself, do a page and an MP4 work, does a home address without a route bring the new words
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/chat-rig.sh"; . "$HERE/rig.sh"; mkdir -p "$S/State" "$S/Config"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"
GW=10.99.0.9; sudo -n route -n add -host $GW 127.0.0.1 -reject >/dev/null; say "      ssh from outside Ghostex: $(ssh -o BatchMode=yes -o ConnectTimeout=5 -o StrictHostKeyChecking=no baker@$GW true 2>&1 | tail -1 | cut -c1-140)"
python3 - "$HERE/seed.json" "$S/Config/native-sidebar-settings.json" "$GW" <<'P'
import json,sys
d=json.load(open(sys.argv[1])); d["remoteMachines"]=[{"id":"remote-kitchen","name":"Kitchen","sshHost":sys.argv[3],"sshUser":"baker"}]; json.dump(d,open(sys.argv[2],"w"))
P
fetch "$TO"; hdiutil attach -quiet -nobrowse -readonly -mountpoint "$W/mnt" "$W/ghostex-$TO-arm64.dmg" </dev/null; ditto "$W/mnt/Ghostex.app" "$APP"; hdiutil detach -quiet "$W/mnt"
N="$RUNNER_TEMP/programs"; chmod +x "$N"/*; ls "$APP/Contents/MacOS" >"$OUT/app-files.txt"; find "$APP" -type f -name gxserver >>"$OUT/app-files.txt"
cp "$N/ghostex-gpui" "$APP/Contents/MacOS/Ghostex"; find "$APP" -type f -name gxserver -print0 | while IFS= read -r -d '' g; do file "$g" | grep -q Mach-O && cp "$N/gxserver" "$g"; done
/usr/libexec/PlistBuddy -c "Delete :SUFeedURL" "$APP/Contents/Info.plist" 2>/dev/null; xattr -cr "$APP"; codesign --force --deep -s - "$APP" >"$OUT/sign.txt" 2>&1; ok $? "signed locally"
sudo -n tcpdump -i pktap,all -k NP -nn -l 'dst port 53 or multicast' >"$OUT/packets.txt" 2>/dev/null &
open "$APP"; ready; sleep 4; cli add-project "$PROJ" >/dev/null 2>&1; P=$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1); [ -n "$P" ]; ok $? "the built app and its server run"; sleep 10; pic 1-start
cli computers reconnect Kitchen >"$OUT/connect.txt" 2>&1; sleep 6; pic 2-toast; eye see 3 | cut -d' ' -f3- >"$OUT/2-toast.txt"; tr '\n' ' ' <"$OUT/2-toast.txt" | grep -q "turn on Ghostex in"; ok $? "a home address without a route brings the new words"
browser "built app"
ps -axo command= | grep "Ghostex Helper" | grep NetworkService | head -1 >"$OUT/network-process.txt"; grep -oE -- '--disable-features=[^ ]*' "$OUT/network-process.txt" | grep -q AsyncDns; ok $? "AsyncDns is off in the network helper's command line: $(grep -oE -- '--disable-features=[^ ]*' "$OUT/network-process.txt")"
sleep 3; sudo -n pkill tcpdump; n=$(grep -c '(proc Ghostex Helper' "$OUT/packets.txt"); m=$(grep -c 'proc mDNSResponder.*eproc Ghostex Helper' "$OUT/packets.txt"); [ "$n" = 0 ] && [ "$m" -gt 0 ]; ok $? "DNS queries by Ghostex Helper itself: $n, by macOS's resolver for it: $m"
finish
