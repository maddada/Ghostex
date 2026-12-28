#!/bin/bash
# terminals.sh   smoke-test.md step 9 on GitHub's throwaway Mac: running terminals survive the update and going back (scripts/update-and-back.py with signed apps, a copy of its own, never Applications)
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/common.sh"; PY="$W/update-and-back.py"; T=/tmp/mst; D=$HOME/ub
if [ -n "$RUN" ]; then unpack "$(image old)" old; unpack "$(image got)" new; else say "NOTE  rehearsal: $FIRST -> $OLD -> $FIRST"; unpack "$(image first)" old; unpack "$(image old)" new; fi
# macOS shows a program that is just ending as "(sleep)": the script then took the counter's own sleep for a program that must live on
sed 's/\.split("\/")\[-1\] != "sleep"/.split("\/")[-1].strip("()") != "sleep"/' "$HERE/../../.claude/skills/ghostex-release/scripts/update-and-back.py" >"$PY"; grep -c 'strip("()") != "sleep"' "$PY" | sed 's/^/lines mended in the script: /'
N=$HOME/.local/share/agent-work/Ghostex/test-servers/macsign; mkdir -p "$N" $T/zmx $T/user-home "$D"   # what cargo xtask test-server writes, without building it here
cat >"$N/env.sh" <<X
export GHOSTEX_HOME=$T GHOSTEX_GXSERVER_DEV_PORT=58907 GHOSTEX_GXSERVER_BASE_URL=http://127.0.0.1:58907 ZMX_DIR=$T/zmx HOME=$T/user-home
export GHOSTEX_OWNER_KEYS_STORE=file GHOSTEX_AGENT_SKILLS_REMOTE=off GHOSTEX_TELEMETRY_DISABLED=1 GHOSTEX_CRASH_REPORT_DRY_RUN=1
X
run() { local n="$1" r; shift; say "== $n"; perl -e 'alarm shift; exec @ARGV' 240 python3 -I "$PY" "$D" "$@" >"$W/ub.txt" 2>&1; r=$?; tee -a "$OUT/report.txt" <"$W/ub.txt"; [ $r = 0 ] && say "PASS  $n" || say "FAIL  $n (exit $r)"; }
run "terminals start in the old version" start "$W/apps/old.app" --test-server macsign; run "update: terminals live on" swap "$W/apps/new.app"; run "back: terminals live on" swap "$W/apps/old.app"; run "checked once more" check
say "zmx programs now: $(ps -axo comm= | grep '/zmx$' | sort | uniq -c | tr '\n' ' ')"; run "clean end" cleanup; cp "$D/server.log" "$OUT/terminals-server.log" 2>/dev/null
grep -c '^FAIL' "$OUT/report.txt" | sed 's/^/FAIL lines: /'; ! grep -q '^FAIL' "$OUT/report.txt"
