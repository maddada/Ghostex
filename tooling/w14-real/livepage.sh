# livepage.sh   sourced by there.sh and update.sh: a Live page, published with "ghostex show" inside a terminal of the app, then opened in the app
livepage() { local t u i; cp "$HERE/livepage.json" "$W/livepage.json"; rm -f "$W/show.txt" "$W/show.rc"; t=$(newterm Baker); sleep 3
	cli send-text "$t" "$APP/Contents/Resources/Web/gxserver/bin/ghostex show $W/livepage.json --keep-local --json >$W/show.txt 2>&1; echo \$? >$W/show.rc" >/dev/null; cli send-key "$t" enter >/dev/null
	for i in $(seq 90); do [ -s "$W/show.rc" ] && break; sleep 1; done; cp "$W/show.txt" "$OUT/$1-show.txt" 2>/dev/null; [ "$(cat "$W/show.rc" 2>/dev/null)" = 0 ]; ok $? "$1: a Live page is published ($(tr '\n' ' ' <"$W/show.txt" 2>/dev/null | cut -c1-200))"
	u=$(grep -oE 'https?://[^" ]*/visual/[^" ]+' "$W/show.txt" | head -1); [ -n "$u" ] || u=$(grep -oE '/visual/[A-Za-z0-9_-]+' "$W/show.txt" | head -1 | sed 's|^|http://127.0.0.1:58744|')
	[ -n "$u" ] && cli browser open "$u" --reuse none --project-path "$PROJ" >>"$OUT/open.txt" 2>&1; eye wait "Rye bread goes first" 25 >/dev/null; ok $? "$1: the Live page shows in the app"; pic "$1-live-page"; }
