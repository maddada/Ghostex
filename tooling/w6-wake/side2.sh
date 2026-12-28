#!/bin/bash
# chat.sh   on GitHub's throwaway Mac: #3116 in Flow, second round, with a stand-in agent so the side chat is a real one. Attach a made-up file with macOS's own picker in a chat and in a side chat, Escape in the picker, and Save Image from the picture's viewer. No agent runs, nothing is sent
set -uo pipefail; HERE="$(cd "$(dirname "$0")" && pwd)"; W="$RUNNER_TEMP/w6"; OUT="$W/out"; S="$HOME/Library/Application Support/Ghostex"; LG="$HOME/Library/Logs/Ghostex"; APP=/Applications/Ghostex.app; B="$APP/Contents/Resources/Web/gxserver/bin"; F="$W/files"; mkdir -p "$OUT" "$F" "$W/saved" "$W/saved2" "$W/rig" "$HOME/.local/bin"
say() { echo "$*" | tee -a "$OUT/report.txt"; }; cli() { "$B/ghostex" "$@"; }; eye() { "$W/eye" "$@"; }; apid() { pgrep -f "^$APP/Contents/MacOS/" | head -1; }; ready() { local i; for i in $(seq 80); do cli projects >/dev/null 2>&1 && break; sleep .5; done; }
pic() { screencapture -x "$OUT/$1.png"; eye see >"$W/$1.txt" 2>/dev/null; cp "$W/$1.txt" "$OUT/$1.txt"; echo "$(date +%T) picture $1"; }; front() { eye place "$(apid)" 460 30 1440 900; sleep 1.2; }
# macOS's own file window: it belongs to the app or to its helper, and is there when its Open or Save button is
panel() { local i; for i in $(seq 12); do eye windows | grep -qiE "openAndSavePanelService|'(Open|Save)'" && return 0; eye see | grep -qE ' (Favourites|Favorites|Recents|New Folder)$' && return 0; sleep .5; done; return 1; }
choose() { eye key 5 cmd shift; sleep 1.3; printf %s "$1" | pbcopy; eye key 0 cmd; eye key 9 cmd; sleep 1; eye key 36; sleep 1.5; pic "$2"; eye key 36; sleep 2.5; }
[ ! -e "$APP" ] || { say "STOP: there is a Ghostex on this Mac already"; exit 1; }
xcrun swiftc -O -o "$W/eye" "$HERE/eye.swift" 2>&1 | grep -A3 error; eye mode 1920 1080; sleep 2; say "NOTE  $(sw_vers -productVersion), $(eye)"
for x in GHOSTEX_TELEMETRY_DISABLED=1 GHOSTEX_AGENT_SKILLS_REMOTE=off GHOSTEX_CRASH_REPORT_DRY_RUN=1 ; do export "$x"; launchctl setenv "${x%%=*}" "${x#*=}"; done
m=$(hdiutil attach -nobrowse -readonly "$(find "$W/got" -name '*.dmg' | head -1)" | awk -F'\t' '/\/Volumes\//{print $NF}'); ditto "$m/Ghostex.app" "$APP"; hdiutil detach "$m" >/dev/null
cp "$HERE/fakeclaude.py" "$HOME/.local/bin/claude"; chmod +x "$HOME/.local/bin/claude"; launchctl setenv PATH "$HOME/.local/bin:/usr/bin:/bin:/usr/sbin:/sbin"; launchctl setenv RIGLOG "$W/rig"; export RIGLOG="$W/rig"; printf 'export PATH="$HOME/.local/bin:$PATH" RIGLOG="%s"\n' "$W/rig" >>"$HOME/.zshenv"
/usr/bin/python3 -I - "$F" <<'P'
import struct, sys, zlib
w, h = 320, 200; rows = b''.join(b'\0' + b''.join(bytes((200 if (x // 40 + y // 40) % 2 else 40, 120, x * 255 // w)) for x in range(w)) for y in range(h))
c = lambda k, d: struct.pack('>I', len(d)) + k + d + struct.pack('>I', zlib.crc32(k + d))
open(sys.argv[1] + '/bakery-sign.png', 'wb').write(b'\x89PNG\r\n\x1a\n' + c(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0)) + c(b'IDAT', zlib.compress(rows)) + c(b'IEND', b''))
open(sys.argv[1] + '/rye-recipe.txt', 'w').write('Rye bread: 500 g flour, 350 g water, 10 g salt.\n')
P
# the first start makes this a new install, which opens in Flow; the second one has the welcome behind it
open "$APP"; ready; sleep 7; pic 0-first; say "NOTE  $(cli --version 2>/dev/null | head -1)"; p=$(apid); front; eye key 12 cmd; for i in $(seq 30); do kill -0 "$p" 2>/dev/null || break; sleep .5; done; kill -0 "$p" 2>/dev/null && kill "$p"; sleep 1
f=$(find "$S" -name gpui-first-run-onboarding-state.json | head -1); cp "$HERE/onb.json" "${f:-$S/State/gpui-first-run-onboarding-state.json}"; echo seen >"$S/State/flow-hello-v1"
tar -xJf "$HERE/bakery.txz" -C "$W"; ( cd "$W/Bakery"; git init -q 2>/dev/null ); open "$APP"; ready; cli add-project "$W/Bakery" >/dev/null; sleep 6; front; pic 1-start
eye tap "New Session" 6 exact last >/dev/null || eye tap "Bakery" 4 exact >/dev/null; sleep 3; pic 2-chat; read -r bx by <<<"$(eye wait Boost 8)"; [ -n "${by:-}" ] && say "PASS  a Flow chat is open, its text box is at $bx $by" || { say "FAIL  no chat with a text box"; bx=1300 by=770; }
box() { eye click $((bx - 200)) $((by + 40)); sleep .6; }
# Cmd+Option+P opens a small menu, "Images or files" and "Secret"; the first one opens macOS's file window
keyed() { eye key 35 cmd alt; sleep 1.2; eye tap "Images or files" 5 >/dev/null || { say "NOTE  $1: no small menu after Cmd+Option+P"; return 1; }; panel; }; dots() { eye click $((bx - 57)) $((by + 70)); sleep 1.2; }; chip() { eye see 3 >"$W/chip.txt"; cat "$W/chip.txt" >>"$OUT/chips.txt"; grep -qiE "$1" "$W/chip.txt"; }
row() { read -r ox oy <<<"$(eye wait Opus 6 last)"; : "${oy:=887}"; }; box() { row; eye click 1454 $((oy - 31)); sleep .6; }
# menu   opens the chat's "…" menu; up to four tries, and says how many it took
menu() { local i; for i in 1 2 3 4; do row; eye click 1597 "$oy"; sleep 1.4; eye see | grep -qE "Attach a file|Side Chat" && { [ $i = 1 ] || say "NOTE  the menu came at try $i"; return 0; }; pic "menu-try-$i"; sleep 1; done; return 1; }
# side2.sh   third round: Save Image against ~/Downloads, and the side chat
DL="$HOME/Downloads"; menu; eye tap "Attach a file or folder" 5 >/dev/null; sleep 1; eye tap "Images or files" 5 >/dev/null; panel && { sleep 1; choose "$F/bakery-sign.png" 1-picker; }; pic 1-attached
eye click 996 807; sleep 2; pic 2-viewer; eye rclick 1180 480; sleep 1.2; eye tap "Save Image" 5 exact >/dev/null; sleep .8; pic 2-saving; for i in $(seq 20); do n=$(find "$DL" -maxdepth 1 -name '*.png' | head -1); [ -n "$n" ] && break; sleep .5; done
if [ -n "${n:-}" ] && cmp -s "$n" "$F/bakery-sign.png"; then say "PASS  Save Image: $(basename "$n") in Downloads equals the original"; else say "FAIL  Save Image: ${n:-nothing} in Downloads"; fi; eye prompts >"$OUT/2-prompts.txt" 2>/dev/null; eye key 53; sleep 1; eye key 53; sleep 1; front; pic 2-after
box; eye type "hello"; sleep .5; eye key 36; for i in $(seq 20); do eye see | grep -q "Worked for" && break; sleep 1; done; sleep 2; pic 3-sent
if menu; then pic 4-menu; eye tap "Side Chat" 5 >/dev/null; sleep 6; pic 4-side; eye see 3 >"$OUT/4-side-texts.txt"; else say "FAIL  the chat's menu doesn't open"; pic 4-no-menu; fi
# the side chat's own text box: the rightmost placeholder or model name; its "…" stands left of the send button
if eye key 35 cmd alt; sleep 1.4; pic 5-keys; eye see | grep -q "Images or files"; then say "NOTE  side chat: Cmd+Option+P opens the small menu, nothing clicked before"; else read -r cx cy <<<"$(eye wait "mentions agents" 4 last)"; [ -n "${cy:-}" ] || read -r cx cy <<<"$(eye wait "Tab to Queue" 4 last)"; say "NOTE  side chat: clicked its text box at ${cx:-?} ${cy:-?}"; eye click "${cx:-1700}" "${cy:-858}"; sleep .8; eye key 35 cmd alt; sleep 1.4; pic 5-keys-2; fi
eye tap "Images or files" 5 >/dev/null; if panel; then say "PASS  side chat: macOS's file window opens"; sleep 1; choose "$F/rye-recipe.txt" 6-picker; pic 6-attached; eye see 3 >"$OUT/6-texts.txt"; grep -iE "rye|File ?#|recipe" "$OUT/6-texts.txt" | head -4 | while read -r l; do say "NOTE  read on the screen: $l"; done; else say "FAIL  side chat: no file window"; pic 6-no-picker; fi
say "crash reports: $(ls "$LG/crash-reports" 2>/dev/null | grep -vc '^state.json$'), macOS's own: $(ls ~/Library/Logs/DiagnosticReports 2>/dev/null | grep -ci ghostex)"; exit 0
