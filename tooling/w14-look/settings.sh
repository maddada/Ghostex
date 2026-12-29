#!/bin/bash
# settings.sh   opens every Settings page by its own name and takes a picture of each
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/rig.sh"
pages=$(cli settings open --tab nosuchpage 2>&1 | sed -n 's/.*Pages: //p' | tr -d ' ' | tr , ' '); say "      pages: $(wc -w <<<"$pages" | tr -d ' ')"; p0=$(apid); n=0; miss=
for t in $pages; do n=$((n + 1)); cli settings open --tab "$t" >"$OUT/open.txt" 2>&1 || { k=$(grep -oE "settings set [A-Za-z]+ (true|false)" "$OUT/open.txt"); [ -n "$k" ] && cli $k >/dev/null 2>&1; sleep 2; cli settings open --tab "$t" >"$OUT/open.txt" 2>&1; } || { miss="$miss $t(refused: $(tail -1 "$OUT/open.txt" | cut -c1-80))"; continue; }; sleep 1.8; f=$(printf '%02d-%s' $n "$t"); pic "$f"; eye see >"$OUT/$f.txt"; cp "$OUT/open.txt" "$OUT/$f-open.txt"
	[ "$(apid)" = "$p0" ] || { say "FAIL  the app ended on $t"; bad=1; break; }; l=$(wc -l <"$OUT/$f.txt" | tr -d ' '); w=$(grep -iE "went wrong|couldn.t (load|open)|panic|failed to" "$OUT/$f.txt" | head -1); say "      $f: $l lines of text${w:+, LOOK: $w}"; [ "$l" -ge 12 ] || miss="$miss $t(only $l lines)"; done
[ -z "$miss" ]; ok $? "every Settings page opened${miss:+, not:$miss}"; cp "$OUT/open.txt" "$OUT/last-open.txt"; finish
