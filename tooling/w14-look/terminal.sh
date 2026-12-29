#!/bin/bash
# terminal.sh   a terminal prints without a break while the window changes size, then everything must be right again
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/rig.sh"; T=$(newterm Flood); sleep 3; cli focus "$T" >/dev/null 2>&1; sleep 2
cat >"$W/flood.py" <<'P'
import sys, time, os
end = time.time() + 45; n = 0
while time.time() < end:
    sys.stdout.write(''.join('\033[3%dmline %07d\033[0m %s\n' % (1 + (n + i) % 6, n + i, 'bread rolls and rye ' * 6) for i in range(200))); n += 200; open(sys.argv[1], 'w').write(str(n))
c, r = os.get_terminal_size(); print('FLOOD ENDED %d' % n); print('=' * (c - 1) + '|'); print('SIZE %dx%d' % (c, r)); open(sys.argv[1] + '.size', 'w').write('%dx%d' % (c, r))
P
p0=$(apid); cli send-text "$T" "clear; python3 $W/flood.py $W/lines" >/dev/null; cli send-key "$T" enter >/dev/null; sleep 3; a=$(cat "$W/lines"); i=0
for r in 1 2 3; do for s in "900 600" "1600 950" "1100 900" "1700 640" "1000 500" "1300 980" "1820 1000" "860 700"; do i=$((i + 1)); eye place "$(apid)" 60 30 $s; sleep .25; [ $((i % 6)) != 0 ] || pic "during-$i"; done; done; b=$(cat "$W/lines")
[ "$b" -gt "$((a + 20000))" ]; ok $? "the output went on through $i size changes ($a -> $b lines)"; [ "$(apid)" = "$p0" ]; ok $? "the app is the same one, still open"; say "      processor: app $(ps -o %cpu= -p "$p0" | tr -d ' ') %, memory $(($(ps -o rss= -p "$p0") / 1024)) MB"
for i in $(seq 60); do [ -s "$W/lines.size" ] && break; sleep 1; done; sleep 2; pic after-1; eye see 3 >"$OUT/after-1.txt"; N=$(cat "$W/lines"); grep -q "FLOOD ENDED" "$OUT/after-1.txt"; ok $? "the end is on the screen"; for k in $(seq 45); do cli read-text "$T" --lines 40 >"$OUT/text-1.txt" 2>&1; grep -q "FLOOD ENDED $N" "$OUT/text-1.txt" && break; [ $((k % 8)) != 1 ] || say "      read-text, look $k at $(date +%T): last line $(grep -oE "line [0-9]+" "$OUT/text-1.txt" | tail -1) of $((N - 1))"; sleep 1; done; grep -q "line 0*$((N - 1))" "$OUT/text-1.txt" && grep -q "FLOOD ENDED $N" "$OUT/text-1.txt"; ok $? "the last line and the end are in the terminal's text (look $k): $N lines"
front 160 30 1600 950; sleep 1; cli send-text "$T" 'c=$(tput cols); clear; printf "=%.0s" $(seq $((c-1))); echo "|"; echo "ANSWER $((6*7)) cols $c"' >/dev/null; cli send-key "$T" enter >/dev/null; sleep 2.5; pic after-2; eye see 3 >"$OUT/after-2.txt"; cli read-text "$T" --visible >"$OUT/text-2.txt" 2>&1; grep -q "ANSWER 42" "$OUT/text-2.txt"; ok $? "it takes a command at the new size: $(grep -o 'ANSWER 42.*' "$OUT/text-2.txt" | tail -1)"
finish
