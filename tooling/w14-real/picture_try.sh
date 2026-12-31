#!/bin/bash
# W1550, throwaway GitHub Mac ONLY: a picture of the update window made big has to stand in front of that window (on Windows it stood behind).
# The signed, unpublished build of 15.0.2 alone. test-feed.xml offers 15.0.3; its notice is the one of 15.1.0 from this checkout. Nothing is downloaded or installed.
HERE="$(cd "$(dirname "$0")" && pwd)"
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "only on GitHub's Mac"; exit 2; }
printf '127.0.0.1 feedback.ghostex.dev\n::1 feedback.ghostex.dev\n' | sudo tee -a /etc/hosts >/dev/null; sudo dscacheutil -flushcache; sudo killall -HUP mDNSResponder
FROM=${NEW:?}; TO=$FROM
. "$HERE/rig.sh"
mkdir -p "$S/State" "$S/Config"; cp "$HERE/seed.json" "$S/Config/native-sidebar-settings.json"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"
REQ='=identifier "com.madda.ghostex.host" and anchor apple generic and certificate leaf[subject.OU] = "KTKP595G3B"'
put() { local m="$W/mnt-$RANDOM"; mkdir -p "$m"; hdiutil attach -quiet -nobrowse -readonly -mountpoint "$m" "$1" </dev/null && rm -rf "$APP" && ditto "$m/Ghostex.app" "$APP"; hdiutil detach -quiet "$m"; }
serves() { local i; for i in $(seq 90); do cli server status --json 2>/dev/null | grep -q "\"version\": *\"$1\"" && return 0; sleep 1; done; return 1; }
sees() { eye wait "$2" "${3:-15}" >/dev/null; ok $? "$1 (\"$2\")"; }
gone() { sleep 1.5; ! eye wait "$2" 2 >/dev/null; ok $? "$1"; }
NEWEST=15.0.3; FEED="https://raw.githubusercontent.com/maddada/Ghostex/$GITHUB_SHA/tooling/w14-real/test-feed.xml"
N="$W/notice"; mkdir -p "$N/whats-new"; cp -R "$HERE/../../whats-new/15.1.0" "$N/whats-new/15.0.3"; { printf '# Changelog\n\n## 15.0.3 - 2026-12-31\n\n- A test.\n\n'; sed -n '/^## 15.0.2/,$p' "$HERE/../../CHANGELOG.md"; } >"$N/CHANGELOG.md"
export GHOSTEX_WHATS_NEW_DIR="$N/whats-new"; launchctl setenv GHOSTEX_WHATS_NEW_DIR "$GHOSTEX_WHATS_NEW_DIR"

put "$(find "$RUNNER_TEMP/signed" -name "*-arm64.dmg" | head -1)"; codesign --verify --deep --strict -R "$REQ" "$APP" 2>/dev/null; ok $? "the build has our Developer ID"
defaults write com.madda.ghostex.host SUFeedURL "$FEED"; open "$APP"; ready; serves "$TO"; ok $? "it runs"; sleep 5
eye menu "$(apid)" "Check for Updates"; sees "the update window opens" "A Ghostex update is available" 60; sees "with its pictures" "Media Gen shows your pictures first" 20; sleep 2; pic 1-window
eye tap "Media Gen shows your pictures first" 5 dy=-120 >/dev/null; sleep 2; pic 2-big; gone "the big picture covers the window" "Download update"; sees "with its count" "1 of" 5
eye key 124; sleep 1; pic 3-next; sees "the arrow key goes to the next one" "2 of" 5
eye key 53; sleep 1; pic 4-closed; sees "Escape closes only the picture" "Download update" 5
finish
