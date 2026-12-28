#!/usr/bin/env bash
set -uo pipefail
# Pictures of Settings > System > Permissions on a GitHub Mac. For one run only.
[[ "${GITHUB_ACTIONS:-}" == true ]] || exit 1
REPORT="$2"
APP=/Applications/Ghostex.app
CLI="$APP/Contents/Resources/CLI/ghostex"
mkdir -p "$REPORT" /tmp/older
exec >>"$REPORT/details.txt" 2>&1
sw_vers; csrutil status
hdiutil attach -quiet -nobrowse -readonly -mountpoint /tmp/older "$1"
rm -rf "$APP"; ditto /tmp/older/Ghostex.app "$APP"; open "$APP"
for _ in $(seq 60); do pgrep -xq gxserver && break; sleep 1; done
sleep 20
screencapture -x "$REPORT/1-open.png"
"$CLI" settings open --tab macPermissions
sleep 2
screencapture -x "$REPORT/2-asked.png"
osascript -e 'tell application "Ghostex" to activate' -e 'delay 1' -e 'tell application "System Events" to keystroke "j" using {command down, shift down}'
sleep 4
screencapture -x "$REPORT/3-page.png"
osascript -e 'tell application "System Events" to tell process "Ghostex" to get {name, position, size} of windows'
osascript -l JavaScript -e '
	const out = []
	for (const w of Application("System Events").processes.byName("Ghostex").windows()) {
		const left = w.uiElements()
		while (left.length && out.length < 200) {
			const p = left.shift()
			try { out.push(p.role() + " | " + (p.name() || p.description()) + " | " + p.position() + " | " + p.size()); left.push(...p.uiElements()) } catch (e) {}
		}
	}
	out.join("\n")'
find "$HOME/Library/Application Support/Ghostex" -name 'mac-permissions.json' -exec cat {} \; -print
exit 0
