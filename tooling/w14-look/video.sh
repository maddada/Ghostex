#!/bin/bash
# video.sh   an MP4 (H.264 High, AAC, 20 s, the second written into the picture) in the Browser, in Files and on a Live page
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/rig.sh"; mkdir -p "$W/site"; cp "$HERE/clip.mp4" "$PROJ/"; cp "$HERE/clip.mp4" "$W/site/"; cp "$HERE/video.html" "$W/site/index.html"; cp "$HERE/film.html" "$PROJ/"
# the seconds that stand in the picture now, read from the screen
secs() { eye see >"$OUT/$1.txt"; grep -oE 'SEC ?[0-9O]{2}' "$OUT/$1.txt" | tail -1 | tr -d 'SEC ' | tr O 0; }
runs() { local a b; pic "$1-1"; a=$(secs "$1-1"); sleep 3; pic "$1-2"; b=$(secs "$1-2"); [ -n "$a" ] && [ -n "$b" ] && [ "$a" != "$b" ]; ok $? "$2: the seconds in the picture go on (${a:-none} -> ${b:-none}, pictures $1-1 and $1-2)"; }
T=$(newterm Shell); sleep 2; cli focus "$T" >/dev/null 2>&1; sleep 2
nohup /usr/bin/python3 -I "$HERE/site.py" 58993 "$W/site" "$OUT/browser-result.json" >/dev/null 2>&1 </dev/null & sleep 1
cli browser open http://127.0.0.1:58993/ --reuse none --project-path "$PROJ" >"$OUT/open.txt" 2>&1; for i in $(seq 50); do [ -s "$OUT/browser-result.json" ] && break; sleep 1; done
/usr/bin/python3 - "$OUT/browser-result.json" >"$W/r.txt" <<'P'
import json, sys
try: r = json.loads(open(sys.argv[1]).readline())
except Exception as e: print("1|Browser: the page reported nothing (%s)" % e); sys.exit()
c, p, j = r.get('can', {}), r.get('play', {}), r.get('jumps', [])
def o(good, t): print("%d|%s" % (0 if good else 1, t))
o(all(v == 'probably' for v in c.values()) and c, "Browser: canPlayType %s" % json.dumps(c))
o(p and p['to'] - p['from'] > 2.4, "Browser: the time runs, %s -> %s in %s s" % (p.get('from'), p.get('to'), p.get('wall')))
o(p and p['frames'] > 30 and p['changed_percent'] > 1, "Browser: the picture moves, %s new frames, %s %% of the picture changed, %s, %s s long" % (p.get('frames'), p.get('changed_percent'), p.get('size'), p.get('length')))
o(p and p['muted'] and p['audio_bytes'] > 0, "Browser: muted, and the AAC sound is decoded (%s bytes)" % p.get('audio_bytes'))
o(len(j) == 3 and all(x['seeked'] and x['to'] <= x['then'] < x['to'] + 2.5 and x['changed_percent'] > 1 for x in j), "Browser: jumping works: %s" % ", ".join("to %s, then %s" % (x['to'], x['then']) for x in j))
o(not r.get('error') and not r.get('failed'), "Browser: no error (%s %s), frames %s" % (r.get('error'), r.get('failed'), r.get('dropped')))
P
while IFS='|' read -r c t; do ok "$c" "$t"; done <"$W/r.txt"; runs browser "Browser"
cli open "$PROJ/clip.mp4" >"$OUT/files-open.txt" 2>&1; sleep 5; pic files-0; eye see >"$OUT/files-0.txt"; read -r x y <<<"$(eye wait SEC 4)"; [ -z "${y:-}" ] || eye click "$x" "$y"; sleep 1; runs files "Files"
cli show --session "$T" --purpose report "$PROJ/film.html" >"$OUT/show.txt" 2>&1; sed 's/^/      show: /' "$OUT/show.txt" | head -12 | cut -c1-240 | tee -a "$OUT/report.txt"; sleep 6; runs live "Live page"; eye tree "$(apid)" >"$OUT/tree.txt" 2>/dev/null
finish
