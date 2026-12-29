#!/usr/bin/env bash
set -euo pipefail
# Trial only. When does macOS ask about local networks? Answers no question of macOS.
# trial-local-network.sh <way> <older .dmg> <newer .dmg> <installer .dmg> <report folder>
#   same       the older one, with a terminal, closed and opened again
#   swap       the newer one put in its place without the installer
#   installer  the newer one through the installer; only the installer's own button is pressed
#   early      like installer, with one that registers the new app with macOS and waits before it opens it
#   late       like swap, with the new app registered again every second while it starts
#   resolver   like installer, with the built-in browser's own DNS client off from the first start on
#   own        Ghostex's own update to the newest release (its updater, download and restart, without its window)
[[ "${GITHUB_ACTIONS:-}" == true ]] || exit 1
WAY="$1" OLDER="$2" NEWER="$3" INSTALLER="$4" REPORT="$5"
APP=/Applications/Ghostex.app
CLI="$APP/Contents/Resources/CLI/ghostex"
MOUNT="$(mktemp -d)"
mkdir -p "$REPORT" "$HOME/Library/Application Support/Ghostex/State"
say() { printf '%s  %s\n' "$(date +%T)" "$*" | tee -a "$REPORT/report.txt"; }
version() { /usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist"; }
put() {
	hdiutil attach -quiet -nobrowse -readonly -mountpoint "$MOUNT" "$1"
	rm -rf "$APP"
	ditto "$MOUNT/Ghostex.app" "$APP"
	hdiutil detach -quiet "$MOUNT"
}
close() {
	osascript -e 'tell application id "com.madda.ghostex.host" to quit' >/dev/null 2>&1 || true
	for _ in {1..20}; do pgrep -xq Ghostex || return 0; sleep 1; done
	say "Ghostex did not close"
}
question() {
	osascript -l JavaScript -e "function run() {
		const words = []
		for (const process of Application('System Events').processes.whose({ name: 'UserNotificationCenter' })())
			for (const window of process.windows()) for (const part of window.entireContents())
				try { if (part.role() === 'AXStaticText') words.push(part.value()) } catch (err) {}
		return words.join(' ')
	}" 2>/dev/null || true
}
# Watches for $1 seconds.
watch() {
	local started=$SECONDS asked=""
	while ((SECONDS - started < $1)); do
		asked="$(question)"
		[[ -z "$asked" ]] || break
		sleep 2
	done
	say "$2, Ghostex $(version), after $((SECONDS - started)) s: macOS asks: ${asked:-nothing}"
	screencapture -x "$REPORT/$2.png" || true
}
echo '{"firstLaunchSetupComplete":true}' >"$HOME/Library/Application Support/Ghostex/State/gpui-first-run-onboarding-state.json"
CEF="$HOME/Library/Caches/Ghostex/cef"
if [[ "$WAY" == resolver ]]; then
	[[ ! -e "$CEF/Local State" ]] || { say "Ghostex ran here before"; exit 1; }
	mkdir -p "$CEF"
	# Chromium's saved form of --disable-features=AsyncDns.
	echo '{"async_dns":{"enabled":false}}' >"$CEF/Local State"
fi
ME="$(ipconfig getifaddr en0)"
# Everything that leaves for the own network or for all; -k NP prints the program.
sudo tcpdump -l -n -i pktap,all -k NP "(src host $ME or ip6) and (dst net 10.0.0.0/8 or dst net 172.16.0.0/12 or dst net 192.168.0.0/16 or dst net 169.254.0.0/16 or dst net 224.0.0.0/4 or dst host 255.255.255.255 or ip6 multicast)" >"$REPORT/network.txt" 2>"$REPORT/network-errors.txt" &
put "$OLDER"
open "$APP"
for _ in {1..60}; do pgrep -xq gxserver && break; sleep 1; done
sleep 5
"$CLI" create-session kept --no-project --start --cwd "$HOME" >/dev/null
watch 50 before
case "$WAY" in
same) close; open "$APP" ;;
swap) close; put "$NEWER"; open "$APP" ;;
late)
	close
	put "$NEWER"
	open "$APP"
	for _ in {1..14}; do
		/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP" || true
		sleep 1
	done
	;;
installer | early | resolver)
	hdiutil attach -quiet -noautoopen -readonly -mountpoint "$MOUNT" "$INSTALLER"
	open "$MOUNT/Install Ghostex.app"
	sleep 5
	osascript -e 'tell application "System Events" to keystroke return'
	;;
own)
	BEFORE="$(pgrep -xo Ghostex)"
	"$CLI" app-update install >"$REPORT/own-update.txt" 2>&1 || say "the update did not start"
	for _ in {1..240}; do
		sleep 1
		NOW="$(pgrep -xo Ghostex || true)"
		[[ "$(version 2>/dev/null)" == 15.0.2 && -n "$NOW" && "$NOW" != "$BEFORE" ]] && break
	done
	[[ "$(version)" == 15.0.2 ]] || { say "Ghostex did not update itself"; "$CLI" app-update status >>"$REPORT/own-update.txt" 2>&1 || true; }
	;;
esac
for _ in {1..60}; do sleep 1; [[ "$WAY" == same || "$(version 2>/dev/null)" != "" ]] && pgrep -xq Ghostex && break; done
watch 100 "after-$WAY"
cp "$CEF/Local State" "$REPORT/local-state.json" 2>/dev/null || true
say "Ghostex Helper's own queries to port 53: $(grep -a -E '\(proc Ghostex Helper' "$REPORT/network.txt" | grep -c '\.53: ' || true)"
say "program installed at the end: $(shasum -a 256 "$APP/Contents/MacOS/Ghostex" | cut -d' ' -f1)"
ps -Axo pid,ppid,lstart,command | grep -i -E 'ghostex|gxserver|zmx' | grep -v grep | cut -c1-260 >"$REPORT/programs.txt" || true
sudo pkill tcpdump || true
log show --last 9m --style compact --info --debug --predicate '(process == "nehelper" OR process == "nesessionmanager" OR process == "UserNotificationCenter" OR (process == "kernel" AND eventMessage CONTAINS[c] "local network"))' 2>/dev/null | cut -c1-500 >"$REPORT/log.txt" || true
grep -E '^[0-9]{4}' "$REPORT/log.txt" | grep -i -E 'local.?network|prompt|ghostex' | tail -40 >"$REPORT/log-short.txt" || true
