#!/usr/bin/env bash
set -euo pipefail
# Trial only. Does macOS ask about local networks for a published Ghostex, with no installer near it? Presses nothing.
# trial-local-network.sh <published .dmg> <report folder>
[[ "${GITHUB_ACTIONS:-}" == true ]] || exit 1
REPORT="$2"
APP=/Applications/Ghostex.app
mkdir -p "$REPORT/mount" "$HOME/Library/Application Support/Ghostex/State"
say() { printf '%s  %s\n' "$(date +%T)" "$*" | tee -a "$REPORT/report.txt"; }
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$REPORT/mount" "$1"
rm -rf "$APP"
ditto "$REPORT/mount/Ghostex.app" "$APP"
hdiutil detach -quiet "$REPORT/mount"
rmdir "$REPORT/mount"
echo '{"firstLaunchSetupComplete":true}' >"$HOME/Library/Application Support/Ghostex/State/gpui-first-run-onboarding-state.json"
question() {
	osascript -l JavaScript -e "function run() {
		const words = []
		for (const process of Application('System Events').processes.whose({ name: 'UserNotificationCenter' })())
			for (const window of process.windows()) for (const part of window.entireContents())
				try { if (part.role() === 'AXStaticText') words.push(part.value()) } catch (err) {}
		return words.join(' ')
	}" 2>/dev/null || true
}
# Which program sends what to addresses of the own network. -k NP prints the program's name.
sudo tcpdump -l -n -i pktap,all -k NP 'net 10.0.0.0/8 or net 172.16.0.0/12 or net 192.168.0.0/16 or net 169.254.0.0/16 or multicast or broadcast' >"$REPORT/network.txt" 2>"$REPORT/network-errors.txt" &
open "$APP"
START=$SECONDS
say "Ghostex $(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist") opened"
ASKED=""
while ((SECONDS - START < 270)); do
	ASKED="$(question)"
	[[ -z "$ASKED" ]] || break
	((SECONDS - START < 90)) || [[ -n "${PAGE:-}" ]] || {
		PAGE=1
		"$APP/Contents/Resources/CLI/ghostex" settings open --tab macPermissions >/dev/null 2>&1 || true
		say "Permissions page opened"
	}
	sleep 3
done
say "after $((SECONDS - START)) s: macOS asks: ${ASKED:-nothing}"
screencapture -x "$REPORT/end.png" || true
sudo pkill tcpdump || true
grep -a -i -E 'ghostex|gxserver' "$REPORT/network.txt" | head -60 >"$REPORT/network-ghostex.txt" || true
log show --last 6m --style compact --info --predicate '(process == "nehelper" OR process == "UserNotificationCenter" OR process == "mDNSResponder" OR subsystem == "com.apple.networkextension")' 2>/dev/null |
	grep -i -E 'ghostex|gxserver|local.?network' | cut -c1-400 | tail -200 >"$REPORT/log.txt" || true
