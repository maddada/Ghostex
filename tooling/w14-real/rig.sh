# rig.sh   sourced by update.sh and fresh.sh. Only GitHub's throwaway Mac. No address is redirected: feed, disk image and parts are the real ones
set -uo pipefail; [ "${GITHUB_ACTIONS:-}" = true ] || { echo "only on GitHub's Mac"; exit 2; }
. "$HERE/run.env"; W="$RUNNER_TEMP/w14"; OUT="$W/out"; APP=/Applications/Ghostex.app; S="$HOME/Library/Application Support/Ghostex"; LG="$HOME/Library/Logs/Ghostex"; PROJ="$W/Bakery"; bad=0; mkdir -p "$OUT" "$PROJ"
say() { echo "$*" | tee -a "$OUT/report.txt"; }; ok() { if [ "$1" = 0 ]; then say "PASS  $2"; else say "FAIL  $2"; bad=1; fi; }
cli() { "$APP/Contents/Resources/Web/gxserver/bin/ghostex" "$@"; }; eye() { "$W/eye" "$@"; }; apid() { pgrep -f "^$APP/Contents/MacOS/" | head -1; }; ver() { /usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist" 2>/dev/null; }
pic() { screencapture -x "$OUT/$1.png"; }; front() { eye place "$(apid)" 160 30 1600 950; sleep 1; }; ready() { local i; for i in $(seq 100); do cli projects >/dev/null 2>&1 && break; sleep .5; done; }
finish() { cp "$LG"/*host-lifecycle*.log* "$OUT/" 2>/dev/null; say "crash reports: $(ls "$HOME/Library/Logs/DiagnosticReports" 2>/dev/null | grep -ciE 'ghostex|gxserver')"; [ "$bad" = 0 ] && say "ALL PASSED" || say "NOT PASSED"; exit "$bad"; }
[ ! -e "$APP" ] || { say "STOP: there is a Ghostex on this Mac already"; exit 1; }
say "macOS $(sw_vers -productVersion) $(uname -m), $FROM -> $TO"; xcrun swiftc -O -o "$W/eye" "$HERE/eye.swift" 2>&1 | grep -A3 error; eye mode 1920 1080; sleep 2; eye prompts | sort >"$W/prompts-before"
for x in GHOSTEX_TELEMETRY_DISABLED=1 GHOSTEX_AGENT_SKILLS_REMOTE=off GHOSTEX_CRASH_REPORT_DRY_RUN=1; do export "$x"; launchctl setenv "${x%%=*}" "${x#*=}"; done
( cd "$PROJ"; git init -q; echo '# Bakery' >README.md )
asks() { local q; q=$(eye prompts | sort | comm -13 "$W/prompts-before" -); [ -z "$q" ]; ok $? "$1: no question from macOS${q:+: $(tr '\n' ';' <<<"$q" | cut -c1-240)}"; }
fetch() { /usr/bin/curl -fsSL --retry 3 -o "$W/ghostex-$1-arm64.dmg" "https://github.com/maddada/Ghostex/releases/download/v$1/ghostex-$1-arm64.dmg"; ok $? "the published disk image of $1 downloads"; [ -s "$W/ghostex-$1-arm64.dmg" ] || finish; }
genuine() { codesign --verify --deep --strict "$APP" 2>/dev/null; ok $? "$1: the app's signature holds"; spctl -a -vv "$APP" 2>&1 | grep -q "Notarized Developer ID"; ok $? "$1: macOS accepts it, notarized"; }
newterm() { cli create-session "$1" --project-id "$P" --start --json | grep -oE '"globalRef": *"[^"]*"' | tail -1 | cut -d'"' -f4; }
# browser <label>   the browser part from the real address, then a web page and an MP4 in the Browser
browser() { local i c b r t; for i in $(seq $([ "$TO" = 14.3.0 ] && echo 5 || echo 180)); do c=$(find "$S" -type d -path '*components/cef/*' -name 'Chromium Embedded Framework.framework' ! -path '*/.install-*' 2>/dev/null | head -1); b=$(lsof -p "$(apid)" 2>/dev/null | grep -c "components/cef/.*Chromium Embedded Framework$"); [ -n "$c" ] && [ "$b" -gt 0 ] && break; sleep 1; done
	[ -n "$c" ] && { [ "$TO" = 14.3.0 ] || [[ "$c" == *-codecs/* ]]; }; ok $? "$1: the browser part came from the real address (${c#"$S/"})"; [ "$b" -gt 0 ]; ok $? "$1: the running app uses that copy"; codesign --verify --strict "$c" 2>/dev/null; ok $? "$1: its signature holds"
	grep -h '"gpui.cefRuntime' "$LG"/*host-lifecycle*.log* 2>/dev/null | cut -c1-300 >"$OUT/browser-part-log.txt"; grep -h '"firstUse.part' "$LG"/*host-lifecycle*.log* 2>/dev/null | cut -c1-300 >"$OUT/parts-log.txt"; r=$(grep -c failed "$OUT/parts-log.txt"); [ "$r" = 0 ]; ok $? "$1: no other first-use part failed ($r lines, parts: $(grep -oE '"part":"[^"]*"' "$OUT/parts-log.txt" | sort -u | cut -d'"' -f4 | tr '\n' ' '))"
	mkdir -p "$W/site"; cp "$HERE/clip.mp4" "$W/site/"; cp "$HERE/video.html" "$W/site/index.html"; nohup /usr/bin/python3 -I "$HERE/site.py" 58993 "$W/site" "$OUT/mp4-result.json" >/dev/null 2>&1 </dev/null & sleep 1
	t=$(newterm Page); sleep 2; cli focus "$t" >/dev/null 2>&1; sleep 1; front; cli browser open https://example.com/ --reuse none --project-path "$PROJ" >"$OUT/open.txt" 2>&1; eye wait "without needing permission" 25 >/dev/null; ok $? "$1: a web page from the internet shows"; pic "$1-page"
	cli browser open http://127.0.0.1:58993/ --reuse none --project-path "$PROJ" >>"$OUT/open.txt" 2>&1; for i in $(seq 40); do [ -s "$OUT/mp4-result.json" ] && break; sleep 1; done; pic "$1-mp4"
	/usr/bin/python3 -I - "$OUT/mp4-result.json" >"$W/r.txt" <<'P'
import json, sys
try: r = json.loads(open(sys.argv[1]).readline())
except Exception as e: print("1|MP4: the page reported nothing (%s)" % e); sys.exit()
c, p, j = r.get('can', {}), r.get('play', {}), r.get('jumps', [])
good = c and all(v == 'probably' for v in c.values()) and p and p['to'] - p['from'] > 2.4 and p['frames'] > 30 and p['changed_percent'] > 1 and not r.get('error') and not r.get('failed')
print("%d|MP4 plays: canPlayType %s, time %s -> %s, %s new frames, error %s %s" % (0 if good else 1, sorted(set(c.values())), p.get('from'), p.get('to'), p.get('frames'), r.get('error'), r.get('failed')))
print("%d|MP4 jumping works: %s" % (0 if len(j) == 3 and all(x['seeked'] and x['to'] <= x['then'] < x['to'] + 2.5 for x in j) else 1, ", ".join("to %s, then %s" % (x['to'], x['then']) for x in j)))
P
	while IFS='|' read -r r t; do ok "$r" "$1: $t"; done <"$W/r.txt"; }
