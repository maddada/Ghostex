# ctrlg.sh   sourced by there.sh and fresh.sh: the real Ctrl+G in a terminal. bash hands the line to $VISUAL, as Claude Code does with its text box
# CTRLG=yes: the build has the repair, so with nothing saved Ghostex's prompt editor must open with the line in it. CTRLG=no: an older build, nothing saved opens vi; the saved setting then shows that this test would see the editor
editorwin() { eye windows | grep -q "Ghostex Prompt Editor"; }
press() { local t i; t=$(newterm "$2"); sleep 3; cli focus "$t" >/dev/null 2>&1; sleep 1.5; front; cli send-text "$t" "clear; bind '\"\\C-g\": edit-and-execute-command'" >/dev/null; cli send-key "$t" enter >/dev/null; sleep 1.5; cli send-text "$t" "echo rye bread" >/dev/null; sleep 1; eye tap "echo rye bread" 5 last >/dev/null; sleep .5; eye key 5 ctrl
	for i in $(seq 40); do editorwin && break; sleep .5; done; sleep 2; pic "$1"; eye windows >"$OUT/$1.txt"; }
partlog() { grep -h '"firstUse.part"' "$LG"/*host-lifecycle*.log* 2>/dev/null | grep '"prompt-editor"' | sed -E 's/.*"line":"([^"]*)".*/\1/' | tr '\n' ';' | cut -c1-300; }
# the typed line, read inside the editor's own window
inside() { eye see 3 >"$OUT/$1-seen.txt"; /usr/bin/python3 -I - "$OUT/$1.txt" "$OUT/$1-seen.txt" <<'P'
import re, sys
w = [re.search(r"at (-?\d+),(-?\d+) (\d+)x(\d+)", l) for l in open(sys.argv[1]) if "Ghostex Prompt Editor" in l]
if not w: sys.exit(1)
x, y, b, h = map(int, w[0].groups())
for l in open(sys.argv[2]):
    p = l.split(" ", 2)
    if len(p) == 3 and "rye bread" in p[2].lower() and x < int(p[0]) < x + b and y < int(p[1]) < y + h: sys.exit(0)
sys.exit(1)
P
}
shuteditor() { pkill -f GhostexEditor; sleep 1; }
ctrlg() { local f pick; f=$(find "$S" -name native-sidebar-settings.json -type f | head -1); pick=$(grep -oE '"promptEditorBackend"[^,}]*' "$f"); [ -z "$pick" ]; ok $? "Ctrl+G: no editor was ever saved ${pick}"
	press ctrlg-nothing-saved "Rye"; if [ "${CTRLG:-no}" = yes ]; then editorwin; ok $? "Ctrl+G, nothing saved: Ghostex's prompt editor opens, not vi (part: $(partlog))"; pgrep -x vi >/dev/null || pgrep -x vim >/dev/null; [ $? != 0 ]; ok $? "Ctrl+G, nothing saved: no vi runs"
		inside ctrlg-nothing-saved; ok $? "Ctrl+G, nothing saved: the typed line is in the editor"; editorwin && return
	else ! editorwin; ok $? "Ctrl+G, nothing saved: this older build opens no Ghostex editor (vi runs: $(pgrep -x vi >/dev/null || pgrep -x vim >/dev/null && echo yes || echo no))"; fi
	shuteditor; pkill -x vi; pkill -x vim; cli settings set promptEditorBackend monaco >>"$OUT/open.txt" 2>&1; sleep 2; press ctrlg-saved "Oats"; editorwin; ok $? "Ctrl+G with Ghostex's editor saved: it opens (part: $(partlog))"; inside ctrlg-saved; ok $? "Ctrl+G with Ghostex's editor saved: the typed line is in the editor"; }
