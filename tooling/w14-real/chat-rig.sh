# chat-rig.sh   sourced by update.sh: two chats with a stand-in agent (no real one, no sign-in) and three saved settings, looked at before and after the update
W="$RUNNER_TEMP/w14"; mkdir -p "$HOME/.local/bin" "$W/rig"; cp "$HERE/fakeclaude.py" "$HOME/.local/bin/claude"; chmod +x "$HOME/.local/bin/claude"; launchctl setenv PATH "$HOME/.local/bin:/usr/bin:/bin:/usr/sbin:/sbin"; launchctl setenv RIGLOG "$W/rig"; export RIGLOG="$W/rig"; printf 'export PATH="$HOME/.local/bin:$PATH" RIGLOG="%s"\n' "$W/rig" >>"$HOME/.zshenv"
newchat() { cli create-agent claude --project-id "$P" --title "$1" --json | grep -oE '"globalRef": *"[^"]*"' | tail -1 | cut -d'"' -f4; }
tell() { cli send-session-chat-message "$1" "$2" >>"$OUT/send.txt" 2>&1; }; loaf() { cat "$W/rig/loaves" 2>/dev/null || echo 0; }
refs() { cli sessions --all --json 2>/dev/null | grep -oE '"globalRef": *"[^"]*"' | cut -d'"' -f4 | sort -u; }
saved() { find "$S" -name native-sidebar-settings.json -type f | head -1; }
reads() { cli read-session-chat "$1" --all 2>/dev/null; }; has() { eye see 3 >"$OUT/$1.txt"; grep -qiE "$2" "$OUT/$1.txt"; }
chats_before() { local kv; for kv in "completionSound glass" "promptEditorBackend inherit" "terminalFontSize 15"; do cli settings set $kv >>"$OUT/settings.txt" 2>&1 || echo "NOT SET: $kv" >>"$OUT/settings.txt"; done
	A=$(newchat Orders); sleep 4; tell "$A" "Show the newest order first"; for i in $(seq 20); do reads "$A" | grep -q "newest order first\." && break; sleep 1; done; reads "$A" >"$OUT/chat-orders-before.txt"; grep -q "shows the newest order first" "$OUT/chat-orders-before.txt"; ok $? "$FROM: a chat has its answer"
	B=$(newchat Loaves); sleep 4; tell "$B" "Count the loaves"; for i in $(seq 20); do [ "$(loaf)" -ge 2 ] && break; sleep 1; done; [ "$(loaf)" -ge 2 ]; ok $? "$FROM: a second chat works (loaf $(loaf))"; cli focus "$B" >/dev/null 2>&1; sleep 2; front; pic 1-chat; has 1-chat "Loaf [0-9]+ is baked"; ok $? "$FROM: its work shows in the window"
	WP=$(cat "$W/rig/worker" 2>/dev/null); refs >"$OUT/sessions-before.txt"; cp "$(saved)" "$OUT/settings-before.json"; say "      before: $(wc -l <"$OUT/sessions-before.txt" | tr -d ' ') chats and terminals"; }
chats_after() { local a b r; a=$(loaf); refs >"$OUT/sessions-after.txt"; r=$(comm -23 "$OUT/sessions-before.txt" "$OUT/sessions-after.txt" | tr '\n' ' '); [ -s "$OUT/sessions-after.txt" ] && [ -z "$r" ]; ok $? "all chats and terminals are still there${r:+, missing: $r}"
	reads "$A" >"$OUT/chat-orders-after.txt"; grep -q "shows the newest order first" "$OUT/chat-orders-after.txt"; ok $? "the finished chat still has its answer"
	cp "$(saved)" "$OUT/settings-after.json"; /usr/bin/python3 -I - "$OUT/settings-before.json" "$OUT/settings-after.json" >"$W/r.txt" <<'P'
import json, sys
a, b = (json.load(open(f)) for f in sys.argv[1:]); d = [k for k in a if b.get(k) != a[k] and k != "settingsSchemaVersion"]; mine = {k: b.get(k) for k in ("completionSound", "promptEditorBackend", "terminalFontSize")}
print("%d|the saved settings are the same (%d before, %d after; mine: %s)%s" % (1 if d else 0, len(a), len(b), mine, "; different: " + ", ".join("%s %s -> %s" % (k, str(a[k])[:60], str(b.get(k))[:60]) for k in d) if d else ""))
P
	IFS='|' read -r r t <"$W/r.txt"; ok "${r:-1}" "$t"
	sleep 6; b=$(loaf); say "      the working chat: loaf $a, 6 s later $b, its agent $(cat "$W/rig/worker" 2>/dev/null) (before: $WP), agents started: $(grep -c '"start"' "$W/rig/received.log")"; kill -0 "$WP" 2>/dev/null && [ "$b" -gt "$a" ]; ok $? "the working chat worked on through the update, same agent"
	cli focus "$B" >/dev/null 2>&1; sleep 3; front; pic 4-chat; has 4-chat "Loaf [0-9]+ is baked"; m=$(grep -oE 'Loaf [0-9]+' "$OUT/4-chat.txt" | grep -oE '[0-9]+' | sort -n | tail -1); [ "$a" -gt 0 ] && [ "${m:-0}" -ge "$a" ]; ok $? "its new lines show in the window (loaf ${m:-none})"; }
chats_end() { tell "$A" "Show me the diagram of an order"; for i in $(seq 25); do reads "$A" | grep -q "Tell the customer" && break; sleep 1; done; cli focus "$A" >/dev/null 2>&1; sleep 3; front; pic 5-next-message; reads "$A" | grep -q "Tell the customer"; ok $? "the finished chat takes a new message and answers"; cp "$W/rig/received.log" "$OUT/stand-in.txt" 2>/dev/null; }
