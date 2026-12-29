#!/bin/bash
# cef-try.sh   on GitHub's throwaway Mac: the signed app of a build-only run downloads its Browser part (CEF) by itself, unpacks it, shows a page, and shows it again after a restart.
# The part isn't published yet, so this Mac serves it to itself over https, with a certificate made here that only curl is told about. No signing key, no keychain, nothing published.
set -uo pipefail
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "only on GitHub's Mac: it uses the normal Applications and data folders"; exit 2; }
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/run.env"; W="$RUNNER_TEMP/w14"; OUT="$W/out"; APP=/Applications/Ghostex.app; S="$HOME/Library/Application Support/Ghostex"; LG="$HOME/Library/Logs/Ghostex"; TEAM=KTKP595G3B
cli() { "$APP/Contents/Resources/Web/gxserver/bin/ghostex" "$@"; }; mkdir -p "$OUT" "$W/www" "$W/tls" "$S/State"; bad=0
say() { echo "$*" | tee -a "$OUT/report.txt"; }; ok() { if [ "$1" = 0 ]; then say "PASS  $2"; else say "FAIL  $2"; bad=1; fi; }
[ ! -e "$APP" ] || { say "STOP: there is a Ghostex on this Mac already"; exit 1; }
cat "$W/commit.txt" >>"$OUT/report.txt"; say "macOS $(sw_vers -productVersion) $(uname -m)"
dmg="$(find "$W/got" -name '*.dmg' | head -1)"; hdiutil attach -quiet -nobrowse -readonly -mountpoint "$W/mnt" "$dmg" </dev/null; ditto "$W"/mnt/*.app "$APP"; hdiutil detach -quiet "$W/mnt"
# 1. the app: signed for release, no CEF inside, no CEF in its data folders
codesign -d --verbose=4 "$APP" >"$OUT/app-signature.txt" 2>&1; grep -q "^Authority=Developer ID Application" "$OUT/app-signature.txt" && grep -q "^TeamIdentifier=$TEAM$" "$OUT/app-signature.txt" && grep -q "^CodeDirectory .*(.*runtime" "$OUT/app-signature.txt"; ok $? "1a the app is signed with our Developer ID, team $TEAM, hardened runtime"
codesign --verify --deep --strict "$APP"; ok $? "1b the app is unchanged"
[ -z "$(find "$APP" -name 'Chromium Embedded Framework*')" ]; ok $? "1c no CEF inside the app"
part() { find "$S" "$HOME/Library/Caches/Ghostex" "$HOME/.local/share/ghostex" -type d -path '*components/cef/*' -name 'Chromium Embedded Framework.framework' -not -path '*staging*' 2>/dev/null | head -1; }
[ -z "$(part)" ]; ok $? "1d no CEF in the data folders before the first start"
# 2. the part's own address, for curl only
( cd "$W/tls"; openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=W14 test" -keyout ca.key -out ca.crt; openssl req -newkey rsa:2048 -nodes -subj /CN=localhost -keyout s.key -out s.csr; printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth\n' >ext; openssl x509 -req -in s.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 2 -extfile ext -out s.crt; cat s.crt s.key >both.pem ) >/dev/null 2>&1
cat /etc/ssl/cert.pem "$W/tls/ca.crt" >"$W/tls/all.crt"; echo "cacert = \"$W/tls/all.crt\"" >>"$HOME/.curlrc"; echo ok >"$W/mode"; : >"$OUT/asked-for.txt"
nohup /usr/bin/python3 -I "$HERE/parts-tls.py" 58991 "$W/got" "$W/mode" "$OUT/asked-for.txt" "$W/tls/both.pem" >"$W/parts.log" 2>&1 </dev/null &
for x in GHOSTEX_TELEMETRY_DISABLED=1 GHOSTEX_AGENT_SKILLS_REMOTE=off GHOSTEX_CRASH_REPORT_DRY_RUN=1 GHOSTEX_ON_DEMAND_BASE_URL=https://localhost:58991; do export "$x"; launchctl setenv "${x%%=*}" "${x#*=}"; done
for i in $(seq 40); do /usr/bin/curl -sSI -o /dev/null https://localhost:58991/none 2>/dev/null && break; sleep .25; done; /usr/bin/curl -sSI -o /dev/null https://localhost:58991/none; ok $? "2a the part's own address answers curl"
asked() { grep -c ' here /cef-' "$OUT/asked-for.txt"; }
# the page calls back when it has really run in the browser
printf '<!doctype html><title>Signed try</title><body style="background:#0b6;color:#fff;font:48px sans-serif"><h1>Shown by the downloaded Browser part</h1><p id=u></p><script>u.textContent=navigator.userAgent;fetch("/shown-"+location.search.slice(1)+"?"+encodeURIComponent(navigator.userAgent))</script>' >"$W/www/index.html"
nohup /usr/bin/python3 -m http.server 58993 --bind 127.0.0.1 --directory "$W/www" >"$OUT/page-requests.txt" 2>&1 </dev/null &
echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"; mkdir -p "$W/Bakery"
apid() { pgrep -f "^$APP/Contents/MacOS/" | head -1; }
down() { local p i; p=$(apid); [ -z "$p" ] || { kill "$p"; for i in $(seq 40); do kill -0 "$p" 2>/dev/null || break; sleep .25; done; }; }
up() { open "$APP"; for i in $(seq 60); do cli projects >/dev/null 2>&1 && break; sleep .5; done; sleep 5; }
front() { [ -n "${T:-}" ] || T=$(cli create-session Shell --project-id "$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1)" --start --json | grep -oE '"globalRef": *"[^"]*"' | tail -1 | cut -d'"' -f4); sleep 2; cli focus "$T" >/dev/null 2>&1; sleep 2; }
# is the green page really on the screen: at least a tenth of the picture
green() { sips -s format bmp "$OUT/$1.png" --out "$W/$1.bmp" >/dev/null 2>&1; /usr/bin/python3 -I - "$W/$1.bmp" <<'PY'
import struct,sys
b=open(sys.argv[1],"rb").read(); o,=struct.unpack_from("<I",b,10); w,h=struct.unpack_from("<ii",b,18); n=struct.unpack_from("<H",b,28)[0]//8; h=abs(h); row=(w*n+3)//4*4; hit=all_=0
for y in range(0,h,8):
    for x in range(0,w,8):
        p=o+y*row+x*n; B,G,R=b[p],b[p+1],b[p+2]; all_+=1; hit+=(G>140 and R<110 and 60<B<150 and G-R>60)
print("      green part of the picture: %d%%"%(100*hit//all_)); sys.exit(0 if hit*10>=all_ else 1)
PY
}
show() { local i; front; for i in $(seq 30); do cli browser open "http://127.0.0.1:58993/?$1" --reuse none --project-path "$W/Bakery" >"$OUT/open-$1.txt" 2>&1; grep -q '"accepted": true' "$OUT/open-$1.txt" && break; sleep 3; done; for i in $(seq 20); do grep -q "GET /shown-$1?" "$OUT/page-requests.txt" && break; sleep 1; done; sleep 4; screencapture -x "$OUT/$1.png"; grep -q "GET /shown-$1?.*Chrome" "$OUT/page-requests.txt"; }
loaded() { lsof -p "$(apid)" 2>/dev/null | grep -F "$(part)/" >"$OUT/loaded-$1.txt"; [ -n "$(part)" ] && [ -s "$OUT/loaded-$1.txt" ]; }
# 3. first start: downloads, unpacks, shows
up; cli add-project "$W/Bakery" >/dev/null 2>&1; show first; ok $? "3a the page ran in the Browser on the first start (first.png)"; green first >>"$OUT/report.txt"; ok $? "3f the page is visible in first.png"
[ "$(asked)" = 1 ]; ok $? "3b the app asked for the CEF archive once (asked-for.txt: $(asked))"
f="$(part)"; say "      unpacked to: $f"; codesign --verify --deep --strict "$f"; ok $? "3c the unpacked CEF passes macOS's check"
codesign -d --verbose=4 "$f" >"$OUT/cef-signature.txt" 2>&1; [ "$(grep -c '^TeamIdentifier=' "$OUT/cef-signature.txt")" = 1 ] && grep -q "^TeamIdentifier=$TEAM$" "$OUT/cef-signature.txt"; ok $? "3d the CEF is signed by the same team"
loaded first; ok $? "3e the running app uses exactly that copy (loaded-first.txt)"
# 4. restart: the same copy, no new download
p1=$(apid); down; [ -z "$(apid)" ]; ok $? "4a the app ended"; up; [ "$(apid)" != "$p1" ] && show second; ok $? "4b the page ran again after the restart (second.png)"; green second >>"$OUT/report.txt"; ok $? "4e the page is visible in second.png"
[ "$(asked)" = 1 ]; ok $? "4c nothing was downloaded again (asked-for.txt: $(asked))"; loaded second; ok $? "4d the same copy is in use (loaded-second.txt)"
# 5. one changed byte: that copy must not be loaded
down; n="$f/Chromium Embedded Framework"; chmod u+w "$n"; before=$(shasum "$n" | cut -c1-40); printf '\x5a' | dd of="$n" bs=1 seek=100000000 conv=notrunc 2>/dev/null; after=$(shasum "$n" | cut -c1-40); [ "$before" != "$after" ]; ok $? "5a one byte of the CEF is changed"
echo gone >"$W/mode"; up; front; cli browser open "http://127.0.0.1:58993/?changed" --reuse none --project-path "$W/Bakery" >"$OUT/open-changed.txt" 2>&1; sleep 15; screencapture -x "$OUT/changed.png"
! grep -q 'GET /shown-changed?' "$OUT/page-requests.txt"; ok $? "5b no page runs with the changed CEF (changed.png shows what people see)"
[ -z "$(lsof -p "$(apid)" 2>/dev/null | grep -F 'Chromium Embedded Framework')" ]; ok $? "5c the changed CEF isn't loaded"
grep -h "cefRuntime.startFailed" "$LG"/*host-lifecycle*.log* 2>/dev/null | grep -q "failed macOS code-signature verification"; ok $? "5d the app names the reason in its log: the signature check"
# 6. a download that fails at the server: the reason must be the server, never this computer's internet connection (#3161). The CEF part by its log, the prompt editor's red i by log and picture
HL() { cat "$LG"/*host-lifecycle*.log* 2>/dev/null; }
hand() { "$W/hand" "$(apid)" "$@"; }; pic() { local id; read -r id _ <<<"$(hand frame)"; screencapture -x -o -l "$id" "$OUT/$1.png"; }
if [ -n "${FAILURES:-}" ]; then
xcrun swiftc -O -o "$W/hand" "$HERE/hand.swift" 2>&1 | grep error; xcrun swiftc -O -o "$W/words" "$HERE/words.swift" 2>&1 | grep error; "$W/hand" 0 mode 1920 1080 || say "NOTE  no 1920x1080 here"; sleep 2; cli settings set promptEditorBackend monaco | tail -1
for c in github404 gone cut reset; do
	down; find "$S" "$HOME/Library/Caches/Ghostex" "$HOME/.local/share/ghostex" -type d \( -path '*components/cef' -o -path '*components/prompt-editor' \) -prune -exec rm -rf {} + 2>/dev/null
	echo "$c" >"$W/mode"; n=$(HL | wc -l); up; hand place 200 30 1440 900; sleep 1; cli focus "$T" >/dev/null 2>&1; sleep 1; hand key 5 ctrl; sleep 3
	pic "$c-1"; read -r id x y w h _ <<<"$(hand frame)"; sips --resampleWidth "$w" -s format bmp "$OUT/$c-1.png" --out "$W/r.bmp" >/dev/null 2>&1; read -r rx ry _ <<<"$(/usr/bin/python3 -I "$HERE/redbmp.py" "$W/r.bmp" 500 890 | head -1)"
	if [ -n "${ry:-}" ]; then hand move $((x + rx)) $((y + ry)); sleep 1.5; screencapture -x "$OUT/$c-2-hover.png"; "$W/words" "$OUT/$c-2-hover.png" >"$OUT/$c-words.txt" 2>&1; t=$(tr '\n' ' ' <"$OUT/$c-words.txt"); grep -q "server answered with an error" <<<"$t" && ! grep -qi "reach the download server" <<<"$t"; ok $? "6 $c: the prompt editor's red i names the server: $(grep -oiE "prompt editor didn.t download.{0,130}" <<<"$t" | head -1)"; else ok 1 "6 $c: no red i found in $c-1.png"; fi
	for i in $(seq 20); do HL | tail -n +$((n + 1)) >"$OUT/log-$c.txt"; grep -q 'cefRuntime.installFailed' "$OUT/log-$c.txt" && break; sleep 1; done
	l=$(grep -m1 'cefRuntime.installFailed' "$OUT/log-$c.txt"); [ -n "$l" ] && grep -q '"noConnection":false' <<<"$l" && ! grep -q '(no connection)' <<<"$l"; ok $? "6 $c: the Browser part's failure isn't blamed on the connection: $(grep -oE '"error":"[^"]*"|"noConnection":[a-z]*' <<<"$l" | tail -c 330 | tr '\n' ' ')"
done; fi
down; launchctl unsetenv GHOSTEX_ON_DEMAND_BASE_URL; cp "$LG"/*host-lifecycle*.log* "$OUT/" 2>/dev/null; say "crash reports: $(ls "$HOME/Library/Logs/DiagnosticReports" 2>/dev/null | grep -ci ghostex)"
[ "$bad" = 0 ] && say "ALL PASSED" || say "NOT PASSED"; exit "$bad"
