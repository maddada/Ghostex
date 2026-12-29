# rig.sh   sourced: the signed app of the run in the normal folders of GitHub's throwaway Mac, its Browser part served from this Mac, a project, a terminal
set -uo pipefail; [ "${GITHUB_ACTIONS:-}" = true ] || { echo "only on GitHub's Mac"; exit 2; }
W="$RUNNER_TEMP/w14"; OUT="$W/out"; APP=/Applications/Ghostex.app; S="$HOME/Library/Application Support/Ghostex"; LG="$HOME/Library/Logs/Ghostex"; PROJ="$W/Bakery"; bad=0; mkdir -p "$OUT" "$W/tls" "$PROJ" "$S/State"
say() { echo "$*" | tee -a "$OUT/report.txt"; }; ok() { if [ "$1" = 0 ]; then say "PASS  $2"; else say "FAIL  $2"; bad=1; fi; }
cli() { "$APP/Contents/Resources/Web/gxserver/bin/ghostex" "$@"; }; eye() { "$W/eye" "$@"; }; apid() { pgrep -f "^$APP/Contents/MacOS/" | head -1; }
pic() { screencapture -x "$OUT/$1.png"; }; front() { eye place "$(apid)" "${1:-160}" "${2:-30}" "${3:-1600}" "${4:-950}"; sleep 1; }
[ ! -e "$APP" ] || { say "STOP: there is a Ghostex on this Mac already"; exit 1; }
cat "$W/commit.txt" >>"$OUT/report.txt"; say "macOS $(sw_vers -productVersion) $(uname -m)"
xcrun swiftc -O -o "$W/eye" "$HERE/eye.swift" 2>&1 | grep -A3 error; eye mode 1920 1080; sleep 2
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$W/mnt" "$(find "$W/${APPFROM:-got}" -name '*.dmg' | head -1)" </dev/null; ditto "$W/mnt/Ghostex.app" "$APP"; hdiutil detach -quiet "$W/mnt"
( cd "$W/tls"; openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=W14 test" -keyout ca.key -out ca.crt; openssl req -newkey rsa:2048 -nodes -subj /CN=localhost -keyout s.key -out s.csr; printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth\n' >ext; openssl x509 -req -in s.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 2 -extfile ext -out s.crt; cat s.crt s.key >both.pem ) >/dev/null 2>&1
cat /etc/ssl/cert.pem "$W/tls/ca.crt" >"$W/tls/all.crt"; echo "cacert = \"$W/tls/all.crt\"" >>"$HOME/.curlrc"; echo ok >"$W/mode"
nohup /usr/bin/python3 -I "$HERE/parts-tls.py" 58991 "$W/got" "$W/mode" "$OUT/asked-for.txt" "$W/tls/both.pem" >"$W/parts.log" 2>&1 </dev/null &
for i in $(seq 40); do /usr/bin/curl -sSI -o /dev/null https://localhost:58991/none 2>/dev/null && break; sleep .25; done
for x in GHOSTEX_TELEMETRY_DISABLED=1 GHOSTEX_AGENT_SKILLS_REMOTE=off GHOSTEX_CRASH_REPORT_DRY_RUN=1 ${BASE-GHOSTEX_ON_DEMAND_BASE_URL=https://localhost:58991}; do export "$x"; launchctl setenv "${x%%=*}" "${x#*=}"; done
mkdir -p "$S/Config"; cp "$HERE/seed.json" "$S/Config/native-sidebar-settings.json"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"; ( cd "$PROJ"; git init -q; echo '# Bakery' >README.md )
open "$APP"; for i in $(seq 80); do cli projects >/dev/null 2>&1 && break; sleep .5; done; sleep 4; cli add-project "$PROJ" >/dev/null 2>&1; P=$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1)
newterm() { cli create-session "$1" --project-id "$P" --start --json | grep -oE '"globalRef": *"[^"]*"' | tail -1 | cut -d'"' -f4; }
for i in $(seq 90); do grep -qh 'cefRuntime.ready' "$LG"/*host-lifecycle*.log* 2>/dev/null && break; sleep 1; done; grep -qh 'cefRuntime.ready' "$LG"/*host-lifecycle*.log*; ok $? "the app runs and its Browser part is ready"; front; say "      version: $(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")"
finish() { cp "$LG"/*host-lifecycle*.log* "$OUT/" 2>/dev/null; say "crash reports: $(ls "$HOME/Library/Logs/DiagnosticReports" 2>/dev/null | grep -ciE 'ghostex|gxserver')"; [ "$bad" = 0 ] && say "ALL PASSED" || say "NOT PASSED"; exit "$bad"; }
