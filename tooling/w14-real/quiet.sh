#!/bin/bash
# quiet.sh   does the published FROM stay quiet while the real feed's newest version is older than it? Its own check at the start, then the menu's Check for Updates
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/rig.sh"; mkdir -p "$S/State"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"
for i in $(seq 24); do f=$(/usr/bin/curl -fsSL https://raw.githubusercontent.com/maddada/Ghostex/main/appcast.xml | grep -oE '<sparkle:shortVersionString>[^<]+' | head -1 | cut -d'>' -f2); [ "$f" != "$FROM" ] && break; sleep 15; done; say "      the real feed's newest: $f"; [ "$f" != "$FROM" ] || { say "STOP: the feed still has $FROM"; exit 1; }
fetch "$FROM"; hdiutil attach -quiet -nobrowse -readonly -mountpoint "$W/mnt" "$W/ghostex-$FROM-arm64.dmg" </dev/null; ditto "$W/mnt/Ghostex.app" "$APP"; hdiutil detach -quiet "$W/mnt"
id=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP/Contents/Info.plist"); defaults write "$id" SULastCheckTime -date "2026-12-01 00:00:00 +0000"; defaults write "$id" SUEnableAutomaticChecks -bool true
open "$APP"; ready; sleep 3; front; cli add-project "$PROJ" >/dev/null 2>&1; [ "$(ver)" = "$FROM" ]; ok $? "this is $(ver)"
offers() { eye see 3 >"$OUT/$1.txt"; pic "$1"; ! grep -qiE "install update|update available|new version|update to|$f" "$OUT/$1.txt"; ok $? "$1: nothing offers another version$(grep -iE "install update|update available|new version|update to|$f" "$OUT/$1.txt" | head -3 | tr '\n' ';')"; }
sleep 45; say "      its own last check: $(defaults read "$id" SULastCheckTime 2>&1)"; offers 1-by-itself
eye menu "$(apid)" "Check for Updates"; ok $? "the menu has Check for Updates"; sleep 8; offers 2-after-asking; say "      it says: $(grep -iE "up to date|newest|latest|updates" "$OUT/2-after-asking.txt" | cut -d' ' -f3- | tr '\n' ';')"; sleep 30; [ "$(ver)" = "$FROM" ]; ok $? "it is still $(ver)"; finish
