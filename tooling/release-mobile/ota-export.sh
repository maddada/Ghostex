#!/usr/bin/env bash
# Exports the phone app's over-the-air update for Android and iOS from this checkout, one folder per
# target: android (the direct download), android-play (the Google Play app) and ios.
#   <out>/<target>/export/            `expo export` output (Hermes bundle, assets, metadata.json)
#   <out>/<target>/expo-config.json   the public app config the update carries (Constants.expoConfig)
#   <out>/<target>/ota.json           platform, runtime version, release version, the main and phone
#                                     commits, and the update's "What's new"
#   <out>/certificate.pem             the certificate the app verifies updates with
#   <out>/languages/<sha256>.json     the phone's language files (scripts/build-language-files.mjs)
#   <out>/downloads/                  files the app downloads by SHA-256 the first time it needs them
#                                     instead of carrying them (downloads.json and the files it names)
# tooling/release-mobile/ota-publish.mjs signs and uploads it.
#
#   tooling/release-mobile/ota-export.sh <version> <out-dir>
#
# GHOSTEX_OTA_WHATS_NEW (optional) is the update's "What's new" as a JSON array of short lines
# (ota-release.mjs builds it from the phone commits since the last update); without it the update
# carries none. The phone's Settings > Updates shows it.
#
# GHOSTEX_OTA_TARGETS (optional) names the targets to export, space separated (the OTA-only release
# passes the ones its check approved). Without it: every target the installed apps can take
# (`ota-release.mjs release-targets`, which leaves Google Play out while its app has other native code).
#
# The environment matches the GitHub APK and Play bundle builds (tooling/release-mobile/android.sh)
# and the iOS build, so the runtime versions computed here equal the ones inside those binaries.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../release-gpui/common.sh
source "$SCRIPT_DIR/../release-gpui/common.sh"

VERSION="${1:-}"
OUT="${2:-}"
release_gpui_require_version "$VERSION"
[[ -n "$OUT" ]] || {
	echo "usage: ota-export.sh <version> <out-dir>" >&2
	exit 2
}
REPO_ROOT="$(release_gpui_repo_root)"
MOBILE_ROOT="$REPO_ROOT/apps/mobile/app"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

export GHOSTEX_RELEASE_VERSION="$VERSION"
GHOSTEX_RELEASE_BUILD_NUMBER="$(release_gpui_build_number "$VERSION")"
export GHOSTEX_RELEASE_BUILD_NUMBER
GIT_SHA="$(git -C "$REPO_ROOT" rev-parse HEAD)"
MOBILE_SHA="$(git -C "$MOBILE_ROOT" rev-parse HEAD)"
WHATS_NEW="${GHOSTEX_OTA_WHATS_NEW:-[]}"
URGENT="${GHOSTEX_OTA_URGENT:-0}"

cd "$REPO_ROOT"
node apps/mobile/app/scripts/generate-chat-agents.mjs
# The phone's Settings search carries the desktop's words for each setting it shares
# (title, subtitle, choices, hidden search words), generated from the Settings catalog
# (server/src/ghostex_cli/guide/settings-catalog.json, packages/settings-catalog). Regenerate
# them from the release checkout too, so the phone's search never finds settings by older words.
node apps/mobile/app/scripts/generate-settings-search-words.mjs
# The phone's bundled copy of the one session menu (packages/gx-core/src/sidebar_menu/layout.rs),
# which its menus use when the chat core cannot answer. Regenerate it from the release checkout
# too, so a stale copy can never ship.
node apps/mobile/app/scripts/generate-session-menu-layout.mjs
# The phone's language files (not in the bundle: it downloads the picked one from the update
# server) and their fingerprints, which the bundle carries (src/i18n/languageFiles.json). The
# files go to <out>/languages/<sha256>.json; ota-publish.mjs uploads them before the update.
node apps/mobile/app/scripts/build-language-files.mjs --out "$OUT/languages"

cd "$MOBILE_ROOT"
cp certs/certificate.pem "$OUT/certificate.pem"

# CDXC:VoiceMode 2026-12-03 DECISION: The voice chat music other than Calm Loop is no longer in the
# app or the update (Q5945); phones download it from the update server by SHA-256 the first time it
# plays. Those files are not `require`d, so `expo export` leaves them out: copy them here, and
# ota-publish.mjs uploads them before any manifest, so no update reaches phones before its music.
# The list is the one the app checks downloads against (src/voice/music/downloads.json).
MUSIC_DIR="src/voice/music"
rm -rf "$OUT/downloads"
if [[ -f "$MUSIC_DIR/downloads.json" ]]; then
	mkdir -p "$OUT/downloads"
	cp "$MUSIC_DIR/downloads.json" "$OUT/downloads/downloads.json"
	node -e '
		const list = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8"));
		for (const item of list) console.log(item.file);
	' "$MUSIC_DIR/downloads.json" | while IFS= read -r file; do
		cp "$MUSIC_DIR/$file" "$OUT/downloads/$file"
	done
fi
rm -rf "$OUT/android" "$OUT/android-play" "$OUT/ios"
TARGETS="${GHOSTEX_OTA_TARGETS:-$(node "$SCRIPT_DIR/ota-release.mjs" release-targets)}"
[[ -n "$TARGETS" ]] || {
	echo "ota-export.sh: no targets to export" >&2
	exit 1
}
for target in $TARGETS; do
	# The Play app differs natively from the GitHub APK (no installer permission) and in its app
	# config (no APK updater); app.config.js and ota-runtime-version.js read both from this flag.
	case "$target" in
	android | ios)
		platform="$target"
		export GHOSTEX_ANDROID_SELF_UPDATE=1
		;;
	android-play)
		platform=android
		export GHOSTEX_ANDROID_SELF_UPDATE=0
		;;
	*)
		echo "ota-export.sh: unknown target $target" >&2
		exit 2
		;;
	esac
	dir="$OUT/$target"
	mkdir -p "$dir"
	bunx expo export --platform "$platform" --output-dir "$dir/export"
	bunx expo config --type public --json >"$dir/expo-config.json"
	runtime="$(node scripts/ota-runtime-version.js "$platform")"
	PLATFORM="$platform" RUNTIME="$runtime" GIT_SHA="$GIT_SHA" MOBILE_SHA="$MOBILE_SHA" WHATS_NEW="$WHATS_NEW" URGENT="$URGENT" \
		LIB="$SCRIPT_DIR/ota-release-lib.mjs" node --input-type=module -e '
		const { PLATFORM, RUNTIME, GHOSTEX_RELEASE_VERSION, GIT_SHA, MOBILE_SHA, WHATS_NEW, URGENT, LIB } = process.env;
		const { parseWhatsNew } = await import(LIB);
		const urgency = URGENT === "1" || URGENT === "true" ? "urgent" : undefined;
		const info = { platform: PLATFORM, runtimeVersion: RUNTIME, version: GHOSTEX_RELEASE_VERSION, gitSha: GIT_SHA, mobileSha: MOBILE_SHA, whatsNew: parseWhatsNew(WHATS_NEW), ...(urgency ? { urgency } : {}) };
		process.stdout.write(JSON.stringify(info, null, 2) + "\n");
	' >"$dir/ota.json"
	echo "Exported the $target update for Ghostex $VERSION, runtime $runtime"
done
