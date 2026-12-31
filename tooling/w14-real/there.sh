#!/bin/bash
# there.sh   a new install of TO (the held disk image if there is one, else the public one): the browser part comes, pages and MP4 work; after quitting and starting again the same part is used and nothing is fetched again
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/chat-rig.sh"; . "$HERE/rig.sh"; mkdir -p "$S/State" "$S/Config"; cp "$HERE/seed.json" "$S/Config/native-sidebar-settings.json"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"
D=$(find "$RUNNER_TEMP/signed" -name "ghostex-$TO-*.dmg" 2>/dev/null | head -1); [ -n "$D" ] || { fetch "$TO"; D="$W/ghostex-$TO-arm64.dmg"; }
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$W/mnt" "$D" </dev/null; ditto "$W/mnt/Ghostex.app" "$APP"; hdiutil detach -quiet "$W/mnt"; genuine "the build"; [ "$(ver)" = "$TO" ]; ok $? "this is $(ver)"
codesign -dv --verbose=4 "$APP" 2>&1 | grep -E "^(Identifier|TeamIdentifier|Authority|CodeDirectory|Runtime)" >"$OUT/signature.txt"; grep -q "flags=0x10000(runtime)" "$OUT/signature.txt" && grep -q "^TeamIdentifier=KTKP595G3B" "$OUT/signature.txt"; ok $? "signed by our team, hardened runtime on"
codesign -d --entitlements - "$APP" 2>/dev/null | grep -q disable-library-validation; [ $? != 0 ]; ok $? "library validation is on"
[ -z "$(find "$S" -path '*components/cef/*' -name '*.framework' 2>/dev/null)" ]; ok $? "no browser part before the first start"
open "$APP"; ready; sleep 4; cli add-project "$PROJ" >/dev/null 2>&1; P=$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1); browser "first start"; asks "first start"
F=$(find "$S" -path '*components/cef/*' -name 'Chromium Embedded Framework' -type f | head -1); a=$(stat -f '%i %c' "$F"); p=$(apid); osascript -e 'tell application "Ghostex" to quit' >/dev/null 2>&1; for i in $(seq 40); do kill -0 "$p" 2>/dev/null || break; sleep .5; done; ! kill -0 "$p" 2>/dev/null; ok $? "Ghostex quit by itself"
mv "$OUT/mp4-result.json" "$OUT/mp4-result-1.json"; pkill -f site.py; n=$(grep -h '"gpui.cefRuntime.ready' "$LG"/*host-lifecycle*.log* | wc -l | tr -d ' '); open "$APP"; ready; sleep 4; browser "second start"; b=$(stat -f '%i %c' "$F"); [ "$a" = "$b" ]; ok $? "the same browser part, not fetched again"
[ "$(grep -h '"gpui.cefRuntime.ready' "$LG"/*host-lifecycle*.log* | wc -l | tr -d ' ')" -gt "$n" ] && ! grep -hq '"gpui.cefRuntime.startFailed' "$LG"/*host-lifecycle*.log*; ok $? "the browser part started both times, no failed start"; asks "second start"
. "$HERE/livepage.sh"; livepage "second start"; . "$HERE/ctrlg.sh"; ctrlg; asks "after Ctrl+G"
finish
