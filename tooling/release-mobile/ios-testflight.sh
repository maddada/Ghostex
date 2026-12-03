#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../release-gpui/common.sh
source "$SCRIPT_DIR/../release-gpui/common.sh"

VERSION="${1:-}"
release_gpui_require_version "$VERSION"
REPO_ROOT="$(release_gpui_repo_root)"
OUTPUT="${2:-$(release_gpui_default_output "$REPO_ROOT" "$VERSION" ios-testflight)}"
BUILD_NUMBER="$(release_gpui_build_number "$VERSION")"
MOBILE_ROOT="$REPO_ROOT/apps/mobile/app"
BUNDLE_ID="com.maddada.ghostex.ios"
TEAM_ID="KTKP595G3B"
# true stops after the archive and its Info.plist checks: a compile and signing check that
# uploads nothing, so it never uses up the version's build number at App Store Connect.
ARCHIVE_ONLY="${GHOSTEX_IOS_ARCHIVE_ONLY:-false}"
case "$ARCHIVE_ONLY" in
true | false) ;;
*)
	echo "GHOSTEX_IOS_ARCHIVE_ONLY must be true or false, got $ARCHIVE_ONLY" >&2
	exit 1
	;;
esac

release_gpui_require_command bun
release_gpui_require_command pod
release_gpui_require_command xcodebuild
: "${GHOSTEX_ASC_KEY_PATH:?Missing App Store Connect API key path}"
: "${GHOSTEX_ASC_KEY_ID:?Missing App Store Connect API key ID}"
: "${GHOSTEX_ASC_ISSUER_ID:?Missing App Store Connect API issuer ID}"
: "${GHOSTEX_IOS_SIGNING_CERT_SHA256:?Missing the reused signing certificate fingerprint from the workflow import step}"

export GHOSTEX_RELEASE_VERSION="$VERSION"
export GHOSTEX_RELEASE_BUILD_NUMBER="$BUILD_NUMBER"

# The React Native app's list of chat-capable agents is generated from
# packages/shared/session-chat-agents.ts. Regenerate it from the release checkout so a
# committed list from an earlier revision can never reach the TestFlight archive.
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
# server) and their fingerprints, which the bundle carries (src/i18n/languageFiles.json).
node apps/mobile/app/scripts/build-language-files.mjs

cd "$MOBILE_ROOT"
bunx expo prebuild --platform ios --no-install
pod install --project-directory=ios

ARCHIVE_PATH="$RUNNER_TEMP/Ghostex-$VERSION.xcarchive"
EXPORT_PATH="$RUNNER_TEMP/Ghostex-$VERSION-upload"
EXPORT_OPTIONS="$RUNNER_TEMP/Ghostex-$VERSION-ExportOptions.plist"
cat >"$EXPORT_OPTIONS" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>method</key><string>app-store-connect</string>
  <key>destination</key><string>upload</string>
  <key>signingStyle</key><string>automatic</string>
  <key>teamID</key><string>$TEAM_ID</string>
  <key>manageAppVersionAndBuildNumber</key><false/>
  <key>uploadSymbols</key><true/>
</dict></plist>
PLIST

AUTH_ARGS=(
	-allowProvisioningUpdates
	-authenticationKeyPath "$GHOSTEX_ASC_KEY_PATH"
	-authenticationKeyID "$GHOSTEX_ASC_KEY_ID"
	-authenticationKeyIssuerID "$GHOSTEX_ASC_ISSUER_ID"
)

xcodebuild \
	-workspace ios/Ghostex.xcworkspace \
	-scheme Ghostex \
	-configuration Release \
	-destination 'generic/platform=iOS' \
	-archivePath "$ARCHIVE_PATH" \
	DEVELOPMENT_TEAM="$TEAM_ID" \
	CODE_SIGN_STYLE=Automatic \
	"${AUTH_ARGS[@]}" \
	archive

INFO_PLIST="$ARCHIVE_PATH/Products/Applications/Ghostex.app/Info.plist"
[[ -f "$INFO_PLIST" ]] || {
	echo "Archived Ghostex.app Info.plist is missing" >&2
	exit 1
}
[[ "$(plutil -extract CFBundleIdentifier raw "$INFO_PLIST")" == "$BUNDLE_ID" ]]
[[ "$(plutil -extract CFBundleShortVersionString raw "$INFO_PLIST")" == "$VERSION" ]]
[[ "$(plutil -extract CFBundleVersion raw "$INFO_PLIST")" == "$BUILD_NUMBER" ]]

# The archive must carry the reused certificate. A different one means xcodebuild created its own,
# which the certificate cleanup keeps (it is newer than the reused one), so this stops loudly instead.
codesign -d --extract-certificates="$RUNNER_TEMP/ghostex-archive-signer-" "$ARCHIVE_PATH/Products/Applications/Ghostex.app" 2>/dev/null
SIGNER_SHA256="$(shasum -a 256 "$RUNNER_TEMP/ghostex-archive-signer-0" | cut -d' ' -f1)"
[[ "$SIGNER_SHA256" == "$GHOSTEX_IOS_SIGNING_CERT_SHA256" ]] || {
	echo "Ghostex.app is signed with certificate SHA-256 $SIGNER_SHA256, not the reused one ($GHOSTEX_IOS_SIGNING_CERT_SHA256)" >&2
	exit 1
}
echo "Ghostex.app is signed with the reused signing certificate."

if [[ "$ARCHIVE_ONLY" == true ]]; then
	echo "Archived Ghostex $VERSION ($BUILD_NUMBER); archive-only run, nothing was uploaded."
	exit 0
fi

xcodebuild -exportArchive \
	-archivePath "$ARCHIVE_PATH" \
	-exportPath "$EXPORT_PATH" \
	-exportOptionsPlist "$EXPORT_OPTIONS" \
	"${AUTH_ARGS[@]}"

release_gpui_prepare_output "$REPO_ROOT" "$OUTPUT"
printf '{"build_number":"%s","bundle_id":"%s","distribution":"testflight","marketing_version":"%s","status":"uploaded"}\n' \
	"$BUILD_NUMBER" "$BUNDLE_ID" "$VERSION" >"$OUTPUT/testflight-attestation.json"
echo "Apple accepted Ghostex $VERSION ($BUILD_NUMBER) for TestFlight processing."
