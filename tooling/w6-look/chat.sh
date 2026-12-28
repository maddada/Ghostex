#!/bin/bash
# chat.sh   on GitHub's throwaway Mac: #3116 in Flow. Attach a made-up file with macOS's own picker in a chat and in a side chat, Escape in the picker, and Save Image from the picture's viewer. No agent runs, nothing is sent
set -uo pipefail; HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/run.env"; W="$RUNNER_TEMP/w6"; OUT="$W/out"; S="$HOME/Library/Application Support/Ghostex"; LG="$HOME/Library/Logs/Ghostex"; APP=/Applications/Ghostex.app; B="$APP/Contents/Resources/Web/gxserver/bin"; F="$W/files"; mkdir -p "$OUT" "$F" "$W/saved" "$HOME/.local/bin"
say() { echo "$*" | tee -a "$OUT/report.txt"; }; cli() { "$B/ghostex" "$@"; }; eye() { "$W/eye" "$@"; }; apid() { pgrep -f "^$APP/Contents/MacOS/" | head -1; }; ready() { local i; for i in $(seq 80); do cli projects >/dev/null 2>&1 && break; sleep .5; done; }
pic() { screencapture -x "$OUT/$1.png"; eye see >"$W/$1.txt" 2>/dev/null; cp "$W/$1.txt" "$OUT/$1.txt"; echo "$(date +%T) picture $1"; }; front() { eye place "$(apid)" 460 30 1440 900; sleep 1.2; }
# macOS's own file window: it belongs to the app or to its helper, and is there when its Open or Save button is
panel() { local i; for i in $(seq 12); do eye windows | grep -qiE "openAndSavePanelService|'(Open|Save)'" && return 0; eye see | grep -qE ' (Favourites|Favorites|Recents|New Folder)$' && return 0; sleep .5; done; return 1; }
choose() { eye key 5 cmd shift; sleep 1.3; printf %s "$1" | pbcopy; eye key 0 cmd; eye key 9 cmd; sleep 1; eye key 36; sleep 1.5; pic "$2"; eye key 36; sleep 2.5; }
[ ! -e "$APP" ] || { say "STOP: there is a Ghostex on this Mac already"; exit 1; }
xcrun swiftc -O -o "$W/eye" "$HERE/eye.swift" 2>&1 | grep -A3 error; eye mode 1920 1080; sleep 2; say "NOTE  $(sw_vers -productVersion), $(eye)"
for x in GHOSTEX_TELEMETRY_DISABLED=1 GHOSTEX_AGENT_SKILLS_REMOTE=off GHOSTEX_CRASH_REPORT_DRY_RUN=1 ${BASE:+GHOSTEX_ON_DEMAND_BASE_URL=$BASE}; do export "$x"; launchctl setenv "${x%%=*}" "${x#*=}"; done
m=$(hdiutil attach -nobrowse -readonly "$(find "$W/got" -name '*.dmg' | head -1)" | awk -F'\t' '/\/Volumes\//{print $NF}'); ditto "$m/Ghostex.app" "$APP"; hdiutil detach "$m" >/dev/null
printf '#!/bin/sh\necho "2.9.9 (Claude Code)"; [ "$1" = --version ] || sleep 9999\n' >"$HOME/.local/bin/claude"; chmod +x "$HOME/.local/bin/claude"; launchctl setenv PATH "$HOME/.local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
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
# 1  a chat: over the menu
dots; pic 3-menu; if eye tap "Attach a file or folder" 4 >/dev/null; then sleep 1; pic 3-menu-2; eye tap "Images or files" 4 >/dev/null; fi
if panel; then say "PASS  chat: the menu opens macOS's file window"; pic 4-picker; choose "$F/bakery-sign.png" 4-picker-2; pic 5-attached; chip 'bakery-sign|Image ?#? ?1|File ?#? ?1' && say "PASS  chat: the picked picture is in the text box" || say "LOOK  chat: no name of the picture read, see 5-attached"; else say "FAIL  chat: no file window after Images or files"; pic 4-no-picker; eye key 53; fi
# 2  Escape says nothing
box; if keyed chat; then say "PASS  chat: Cmd+Option+P opens it too"; eye key 53; sleep 1.5; pic 6-escape; eye see | grep -qiE "didn.t open|couldn.t" && say "FAIL  chat: Escape brings a message" || say "PASS  chat: Escape closes it without a message"; else say "FAIL  chat: Cmd+Option+P opens no file window"; pic 6-no-picker; fi
# 3  Save Image, from the viewer of that picture
if eye tap "bakery-sign" 3 >/dev/null || eye tap "Image #1" 3 >/dev/null || eye tap "File #1" 3 >/dev/null || eye click $((bx - 300)) $((by - 10)); then sleep 2; pic 7-viewer; eye windows >"$OUT/7-windows.txt"; read -r vx vy <<<"$(sed -nE 's/^[0-9]+ Ghostex pid [0-9]+ layer -?[0-9]+ at ([0-9]+),([0-9]+) ([0-9]+)x([0-9]+) .*/\1 \2 \3 \4/p' "$OUT/7-windows.txt" | awk '$3 > 300 {print int($1 + $3 / 2), int($2 + $4 / 2); exit}')"; say "NOTE  the viewer's middle is at ${vx:-?} ${vy:-?}, Ghostex windows: $(grep -c " Ghostex pid" "$OUT/7-windows.txt")"; eye rclick "${vx:-1180}" "${vy:-480}"; sleep 1.2; pic 7-viewer-menu
	if eye tap "Save Image" 4 exact >/dev/null && panel; then say "PASS  Save Image opens macOS's file window"; eye key 5 cmd shift; sleep 1.3; printf %s "$W/saved" | pbcopy; eye key 9 cmd; sleep 1; eye key 36; sleep 1.5; pic 8-save; eye key 36; sleep 3; pic 9-saved; s=$(find "$W/saved" -type f | head -1); [ -n "$s" ] && cmp -s "$s" "$F/bakery-sign.png" && say "PASS  Save Image: $(basename "$s") equals the original" || say "FAIL  Save Image: ${s:-nothing} saved, $(ls -l "$W/saved" | tail -1)"; else say "FAIL  Save Image opens no file window"; pic 8-no-save; eye key 53; fi; eye key 53; sleep 1; fi
# 4  a side chat
front; dots; if eye tap "Side Chat" 4 >/dev/null; then sleep 4; pic 10-side; read -r cx cy <<<"$(eye see 3 | awk '/Boost|Tab to Queue|Ask|Message/{print $1,$2}' | sort -n | tail -1)"; say "NOTE  side chat's text box near ${cx:-?} ${cy:-?}"; eye click "${cx:-1700}" "${cy:-800}"; sleep .8
	if keyed "side chat"; then say "PASS  side chat: the file window opens"; choose "$F/rye-recipe.txt" 11-side-picker; pic 12-side-attached; chip 'rye-recipe|File ?#? ?1' && say "PASS  side chat: the picked file is in a text box, see 12 for which" || say "LOOK  side chat: no name of the file read, see 12-side-attached"; else say "FAIL  side chat: no file window"; pic 11-side-no-picker; fi; else say "FAIL  no Side Chat in the menu"; pic 10-no-side; eye key 53; fi
say "crash reports: $(ls "$LG/crash-reports" 2>/dev/null | grep -vc '^state.json$'), macOS's own: $(ls ~/Library/Logs/DiagnosticReports 2>/dev/null | grep -ci ghostex)"; eye prompts >"$OUT/prompts.txt"; exit 0
