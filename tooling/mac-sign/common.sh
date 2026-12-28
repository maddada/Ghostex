# common.sh   sourced by signin.sh and terminals.sh
set -uo pipefail; . "$HERE/run.env"; W="$RUNNER_TEMP/mac-sign"; OUT="$W/out"; mkdir -p "$OUT" "$W/apps"
say() { echo "$*" | tee -a "$OUT/report.txt"; }
ok() { local n="$1" r; shift; if r=$("$@" 2>&1); then say "PASS  $n"; else say "FAIL  $n: $(echo "$r" | tail -2 | tr '\n' ' ' | cut -c1-240)"; return 1; fi; }
plist() { /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist" 2>/dev/null; }
# <disk image> <name>: its app into $W/apps/<name>.app, with the checks that Apple's signature is a real one
unpack() { local m a="$W/apps/$2.app"; m=$(hdiutil attach -nobrowse -readonly "$1" | awk -F'\t' '/\/Volumes\//{print $NF}'); ditto "$m/Ghostex.app" "$a"; hdiutil detach "$m" >/dev/null 2>&1 || true
	say "NOTE  $2 is $(plist "$a" CFBundleShortVersionString), build $(plist "$a" CFBundleVersion), $(codesign -dvv "$a" 2>&1 | grep -m1 '^Authority' | cut -d: -f1)"; ok "$2: signature holds" codesign --verify --deep --strict "$a"; ok "$2: macOS accepts it (spctl)" spctl -a -vv "$a"; }
image() { find "$W/$1" -name '*.dmg' 2>/dev/null | head -1; }
