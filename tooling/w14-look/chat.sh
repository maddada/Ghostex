#!/bin/bash
# chat.sh   a chat with a stand-in agent (no real one, no sign-in): message, answer with a diagram, a long history, a question with Allow; then a Live page with an MP4 opened from its card
HERE="$(cd "$(dirname "$0")" && pwd)"; W="$RUNNER_TEMP/w14"; mkdir -p "$HOME/.local/bin" "$W/rig"; cp "$HERE/fakeclaude.py" "$HOME/.local/bin/claude"; chmod +x "$HOME/.local/bin/claude"; launchctl setenv PATH "$HOME/.local/bin:/usr/bin:/bin:/usr/sbin:/sbin"; launchctl setenv RIGLOG "$W/rig"; export RIGLOG="$W/rig"; printf 'export PATH="$HOME/.local/bin:$PATH" RIGLOG="%s"\n' "$W/rig" >>"$HOME/.zshenv"
. "$HERE/rig.sh"; cp "$HERE/clip.mp4" "$HERE/film.html" "$PROJ/"
secs() { eye see >"$OUT/$1.txt"; grep -oE 'SEC ?[0-9O]{2}' "$OUT/$1.txt" | tail -1 | tr -d 'SEC ' | tr O 0; }; has() { eye see >"$OUT/$1.txt"; grep -qiE "$2" "$OUT/$1.txt"; }
C=$(cli create-agent claude --project-id "$P" --title Orders --json | grep -oE '"globalRef": *"[^"]*"' | tail -1 | cut -d'"' -f4); sleep 4; cli focus "$C" >/dev/null 2>&1; sleep 3; pic 1-empty
tell() { cli send-session-chat-message "$C" "$1" >>"$OUT/send.txt" 2>&1; }
tell "Show the newest order first"; sleep 6; pic 2-answer; has 2-answer "newest order first" && grep -q '"user"' "$W/rig/received.log"; ok $? "the message reached the stand-in and its answer shows"
tell "Show me the diagram of an order"; sleep 8; pic 3-diagram; has 3-diagram "In stock"; ok $? "an answer with a diagram and a formula is drawn"
tell "Deploy the shop"; sleep 6; pic 4-question; has 4-question "git push"; ok $? "a question for permission shows"; read -r x y <<<"$(eye tap Allow 4 || eye tap Approve 4)"; sleep 3; pic 5-allowed; grep '"answer"' "$W/rig/received.log" | grep -q allow; ok $? "Allow reaches the agent"
cli stop-session "$C" >/dev/null 2>&1; eye key 53; sleep 1
cli show --session "$C" --purpose report "$PROJ/film.html" >"$OUT/show.txt" 2>/dev/null; sed -n '/^```visual/,/^```$/p' "$OUT/show.txt" >"$PROJ/card.md"; [ -s "$PROJ/card.md" ]; ok $? "the Live page is published"
D=$(cli create-agent claude --project-id "$P" --title Film --json | grep -oE '"globalRef": *"[^"]*"' | tail -1 | cut -d'"' -f4); sleep 3; cli focus "$D" >/dev/null 2>&1; C=$D; sleep 2; tell "Post the file $PROJ/card.md"; sleep 6; pic 6-card; has 6-card "Bakery film"; ok $? "its card shows in the chat"
eye tap "Bakery film" 5 last >/dev/null; sleep 5; pic 7-page; eye windows >"$OUT/7-windows.txt"; read -r x y <<<"$(eye wait SEC 5)"; [ -n "${y:-}" ] && eye click "$x" "$y"; sleep 1.5; pic 8-play-1; a=$(secs 8-play-1); sleep 3; pic 8-play-2; b=$(secs 8-play-2); [ -n "$a" ] && [ -n "$b" ] && [ "$a" != "$b" ]; ok $? "Live page: the MP4 plays, the seconds in the picture go on (${a:-none} -> ${b:-none})"
eye tap "Bakery film" 2 >/dev/null; eye key 53; sleep 1; tell "Make a long history"; sleep 14; pic 9-long; t0=$(eye see | md5); eye scroll 1000 500 4000; sleep 1.5; pic 9-long-up; [ "$(eye see | md5)" != "$t0" ]; ok $? "a chat with 200 long turns shows and scrolls"
cp "$W/rig/received.log" "$OUT/stand-in.txt" 2>/dev/null; finish
