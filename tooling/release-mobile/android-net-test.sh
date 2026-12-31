#!/usr/bin/env bash
# Builds "Ghostex Net Test": the phone app with its connection timings on (apps/mobile/app/src/netlog/),
# as an app of its own beside the normal one. It is for a direct install and never released.
#
#   tooling/release-mobile/android-net-test.sh <output folder>
#
# Needs ANDROID_HOME, a Java 17, the staged tunnel library (apps/mobile/tailcat-bridge/build.sh --target android)
# and the chat page (tooling/release-mobile/chat-core-page.sh). GHOSTEX_ANDROID_ABIS as in android.sh.
#
# CDXC:Release 2026-12-30 WHY: its own application id (io.ghostex.nettest) keeps the person's app, pairings and data as
# they are, and is also what turns the timings on (src/netlog/netlogOn.ts). Everything that differs is changed in the
# generated android/ folder: app.json and app.config.js count towards the version that decides which installed phones
# take an over-the-air update. It has no update server, no self-updater, no Google push and no link or share target, so
# it can neither take the normal app's updates nor open in its place.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
MOBILE_ROOT="$REPO_ROOT/apps/mobile/app"
OUTPUT="${1:?Usage: android-net-test.sh <output folder>}"
APPLICATION_ID="io.ghostex.nettest"
# Kept between builds, so a newer test app installs over the last one. Never the release key.
KEY_DIR="${GHOSTEX_NET_TEST_KEY_DIR:-$HOME/.local/share/ghostex-net-test-key}"
BUILD_TOOLS="${ANDROID_HOME:?ANDROID_HOME is required}/build-tools/37.0.0"

for command in bun node java keytool unzip; do
	"$command" --version >/dev/null 2>&1 || command -v "$command" >/dev/null || {
		echo "$command is required" >&2
		exit 1
	}
done
read -r -a ABIS <<<"${GHOSTEX_ANDROID_ABIS:-arm64-v8a x86_64}"
for abi in "${ABIS[@]}"; do
	[[ -s "$MOBILE_ROOT/modules/ghostex-native/android/src/main/jniLibs/$abi/libgojni.so" ]] || {
		echo "The tunnel library for $abi is missing: run apps/mobile/tailcat-bridge/build.sh --target android" >&2
		exit 1
	}
done
[[ -s "$MOBILE_ROOT/assets/chat-core/chat-core.html" ]] || {
	echo "The chat page is missing: run tooling/release-mobile/chat-core-page.sh" >&2
	exit 1
}

if [[ ! -s "$KEY_DIR/key.jks" ]]; then
	(
		umask 077
		mkdir -p "$KEY_DIR"
		node -e 'process.stdout.write(require("crypto").randomBytes(24).toString("hex"))' >"$KEY_DIR/password"
	)
	NET_TEST_PASSWORD="$(<"$KEY_DIR/password")" keytool -genkeypair -keystore "$KEY_DIR/key.jks" -alias nettest \
		-keyalg RSA -keysize 3072 -validity 10000 -dname "CN=Ghostex Net Test" \
		-storepass:env NET_TEST_PASSWORD -keypass:env NET_TEST_PASSWORD
	chmod 600 "$KEY_DIR/key.jks"
fi

# Nothing of a release: without the version there is no update server, and with 0 no self-updater (app.config.js).
unset GHOSTEX_RELEASE_VERSION GHOSTEX_RELEASE_BUILD_NUMBER GHOSTEX_OTA_SERVER
export GHOSTEX_ANDROID_SELF_UPDATE=0
# Its feedback and crash reports would look like the real app's.
export EXPO_PUBLIC_GHOSTEX_FEEDBACK_RELAY_URL="${EXPO_PUBLIC_GHOSTEX_FEEDBACK_RELAY_URL:-http://127.0.0.1:9}"
# Says in every batch of timings which build they come from, as in the file's name: the version stays the same.
LABEL="${GHOSTEX_NET_TEST_LABEL:-$(git -C "$MOBILE_ROOT" rev-parse --short HEAD)}"
export EXPO_PUBLIC_GHOSTEX_NET_TEST_LABEL="$LABEL"
# Puts src/netlog/overSsh.ts into this app, and into no other: without the value the bundler leaves the file out. The
# bundler keeps files it has read in the temporary folder with such values filled in, so this build has one of its own.
export EXPO_PUBLIC_GHOSTEX_NET_TEST=1
export TMPDIR="${XDG_CACHE_HOME:-$HOME/.cache}/ghostex-net-test"
mkdir -p "$TMPDIR"
ORG_GRADLE_PROJECT_ghostexReleaseStoreFile="$KEY_DIR/key.jks"
ORG_GRADLE_PROJECT_ghostexReleaseStorePassword="$(<"$KEY_DIR/password")"
ORG_GRADLE_PROJECT_ghostexReleaseKeyAlias=nettest
ORG_GRADLE_PROJECT_ghostexReleaseKeyPassword="$ORG_GRADLE_PROJECT_ghostexReleaseStorePassword"
export ORG_GRADLE_PROJECT_ghostexReleaseStoreFile ORG_GRADLE_PROJECT_ghostexReleaseStorePassword
export ORG_GRADLE_PROJECT_ghostexReleaseKeyAlias ORG_GRADLE_PROJECT_ghostexReleaseKeyPassword

cd "$REPO_ROOT"
node apps/mobile/app/scripts/generate-chat-agents.mjs
node apps/mobile/app/scripts/generate-settings-search-words.mjs
node apps/mobile/app/scripts/generate-session-menu-layout.mjs
node apps/mobile/app/scripts/build-language-files.mjs

cd "$MOBILE_ROOT"
bunx expo prebuild --platform android --no-install
node "$SCRIPT_DIR/android-net-test-identity.mjs" "$MOBILE_ROOT/android" "$APPLICATION_ID"
./android/gradlew --no-daemon --stacktrace -p android \
	"-Dorg.gradle.jvmargs=-Xmx6g -XX:MaxMetaspaceSize=1g -Dfile.encoding=UTF-8" \
	"-PreactNativeArchitectures=$(
		IFS=,
		echo "${ABIS[*]}"
	)" :app:assembleRelease

APK="$MOBILE_ROOT/android/app/build/outputs/apk/release/app-release.apk"
BADGING="$("$BUILD_TOOLS/aapt" dump badging "$APK")"
[[ "$BADGING" == "package: name='$APPLICATION_ID'"* ]] || {
	echo "The app is not $APPLICATION_ID: ${BADGING%%$'\n'*}" >&2
	exit 1
}
MANIFEST="$("$BUILD_TOOLS/aapt2" dump xmltree --file AndroidManifest.xml "$APK")"
for taken in '"ghostex"' '"ghostex-ec1"' '"ghostex-ts1"' '"ghostex.dev"' 'android.intent.action.SEND' \
	'android.permission.REQUEST_INSTALL_PACKAGES'; do
	if grep -qF -- "$taken" <<<"$MANIFEST"; then
		echo "The test app still has $taken, which belongs to the normal app" >&2
		exit 1
	fi
done
# Counted, not `grep -q`: that stops reading at the first match, and unzip then counts as failed.
[[ "$(unzip -p "$APK" assets/index.android.bundle | grep -acF __GHOSTEX_NET_TEST__)" -gt 0 ]] || {
	echo "The test app came out without its way in for computers that keep no timings yet" >&2
	exit 1
}
[[ "$(unzip -p "$APK" assets/index.android.bundle | grep -acF -- "$LABEL")" -gt 0 ]] || {
	echo "The test app came out without its label $LABEL" >&2
	exit 1
}
"$SCRIPT_DIR/android-release-check.sh" "$APK" "$MOBILE_ROOT/android/app/build/outputs/mapping/release" "$BUILD_TOOLS"
"$BUILD_TOOLS/apksigner" verify "$APK"

mkdir -p "$OUTPUT"
NAME="ghostex-net-test-$LABEL.apk"
cp "$APK" "$OUTPUT/$NAME"
echo "Ghostex Net Test ready: $OUTPUT/$NAME"
