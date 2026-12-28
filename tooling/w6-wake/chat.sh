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
# the bottom row holds still while the box grows, so "…" and the text are found from the model's name
row() { read -r ox oy <<<"$(eye wait Opus 6 last)"; : "${oy:=889}"; }; row; box() { eye click $((bx - 200)) $((oy - 31)); sleep .6; }; dots() { row; eye click $((bx - 57)) "$oy"; sleep 1.2; }
open_panel() { eye windows | grep -qE "'(Open|Save)'"; }; gone() { sleep 1.5; ! open_panel; }
picture() { screencapture -x -t bmp "$W/p.bmp"; sips --resampleWidth 1920 -s format bmp "$W/p.bmp" --out "$W/p2.bmp" >/dev/null 2>&1; /usr/bin/python3 -I "$HERE/findpic.py" "$W/p2.bmp" "$1" "$2" | awk '$2 < 940' | head -1; }
# saveit <name> <folder>   the picture's viewer: right click, Save Image, macOS's file window, and the saved file against the original
saveit() { sleep 2; pic "$1-viewer"; eye windows >"$OUT/$1-windows.txt"; local x y f; read -r x y _ <<<"$(picture 150 1400)"; say "NOTE  $1: big picture at ${x:-?} ${y:-?}"; eye rclick "${x:-1180}" "${y:-480}"; sleep 1.2; pic "$1-menu"
	if eye tap "Save Image" 5 exact >/dev/null && panel; then say "PASS  $1: Save Image opens macOS's file window"; sleep 1.2; eye key 5 cmd shift; sleep 1.3; printf %s "$2" | pbcopy; eye key 0 cmd; eye key 9 cmd; sleep 1; eye key 36; sleep 1.5; pic "$1-panel"; eye key 36; sleep 3; pic "$1-saved"; f=$(find "$2" -type f | head -1)
		if [ -n "$f" ] && cmp -s "$f" "$F/bakery-sign.png"; then say "PASS  $1: $(basename "$f") equals the original"; else say "FAIL  $1: ${f:-nothing} saved"; open_panel && eye key 53; fi; else say "FAIL  $1: no file window after Save Image"; fi; eye key 53; sleep 1; eye key 53; sleep .8; }
# 1  a picture through the menu
dots; eye tap "Attach a file or folder" 5 >/dev/null; sleep 1; eye tap "Images or files" 5 >/dev/null; if panel; then sleep 1; choose "$F/bakery-sign.png" 1-picker; pic 1-attached; read -r px py _ <<<"$(picture 24 90)"; [ -n "${py:-}" ] && say "PASS  chat: the picked picture is in the text box, at $px $py" || say "FAIL  chat: no picture in the text box"; else say "FAIL  chat: no file window"; exit 1; fi
# 2  Escape in the file window: is it really closed?
box; if keyed chat; then sleep 1.5; pic 2-before-escape; eye key 53; if gone; then say "PASS  Escape closes the file window"; else pic 2-after-escape; eye key 53; gone && say "NOTE  Escape closed it at the second press only" || { say "LOOK  Escape doesn't close the file window, Cancel pressed"; eye tap Cancel 4 exact >/dev/null; gone || say "FAIL  Cancel doesn't close it either"; }; fi; pic 2-closed; eye see | grep -qiE "didn.t open|couldn.t" && say "FAIL  closing it brings a message" || say "PASS  closing it brings no message"; else say "FAIL  chat: Cmd+Option+P opens no file window"; fi
# 3  Save Image from the text box's picture
read -r px py _ <<<"$(picture 24 90)"; eye click "${px:-996}" "${py:-807}"; saveit 3-box "$W/saved"; front
# 4  send it to the stand-in, Save Image from the message
box; eye type "hello"; sleep .5; eye key 36; sleep 7; pic 4-sent; tail -4 "$W/rig/received.log" 2>/dev/null | cut -c1-200 >"$OUT/4-agent-got.txt"; grep -q '"user"' "$W/rig/received.log" 2>/dev/null && say "PASS  the stand-in agent got the message" || say "NOTE  the stand-in agent got no message, see 4-sent"
read -r px py pw ph <<<"$(picture 24 900)"; if [ -n "${py:-}" ]; then say "NOTE  the message's picture at $px $py, $pw x $ph"; eye click "$px" "$py"; saveit 4-message "$W/saved2"; else say "LOOK  no picture found in the message, see 4-sent"; fi; front
# 5  the side chat
read -r bx _ <<<"$(eye wait Boost 6 last)"; dots; pic 5-menu; if eye tap "Side Chat" 5 >/dev/null; then sleep 5; pic 5-side; eye see 3 >"$OUT/5-side-texts.txt"; m=$(eye key 35 cmd alt; sleep 1.2; pic 5-side-menu; eye wait "Images or files" 5); say "NOTE  the small menu after Cmd+Option+P, nothing clicked before: ${m:-none}"
	[ -n "$m" ] || { read -r cx cy <<<"$(eye wait "Tab to Queue" 4 last)"; eye click "${cx:-1700}" "${cy:-858}"; sleep .8; eye key 35 cmd alt; sleep 1.2; m=$(eye wait "Images or files" 5); }
	eye tap "Images or files" 4 >/dev/null; if panel; then say "PASS  side chat: the file window opens"; sleep 1; choose "$F/rye-recipe.txt" 6-side-picker; pic 6-side-attached; eye see 3 | grep -iE "rye-recipe|File ?#" | head -4 | while read -r l; do say "NOTE  side chat: read on the screen: $l"; done; else say "FAIL  side chat: no file window"; pic 6-side-no-picker; fi; else say "FAIL  no Side Chat in the menu"; fi
say "crash reports: $(ls "$LG/crash-reports" 2>/dev/null | grep -vc '^state.json$'), macOS's own: $(ls ~/Library/Logs/DiagnosticReports 2>/dev/null | grep -ci ghostex)"; mkdir -p "$OUT/logs"; cp "$LG"/gpui-host-lifecycle.log* "$OUT/logs/" 2>/dev/null; exit 0
