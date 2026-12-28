#!/usr/bin/env bash
set -euo pipefail

# Builds the disk image with the small Mac installer (apps/mac-installer, ai/mac-installer.md) from a published release.
#
# Usage: macos-installer.sh <version>
#
# It packs the Ghostex.app in the release's own disk image, so the installer carries exactly what everyone else gets.
# Apple approves twice: first the app (approving the release's disk image approved the app in it), so that the installed
# app carries its own approval and opens without internet, then the installer around it, because Apple can't look inside
# the packed app.
#
# Needs a Mac with the Developer ID certificate and notarytool credentials (GHOSTEX_CODE_SIGN_IDENTITY,
# GHOSTEX_NOTARY_PROFILE), gh signed in, about 4.5 GB of free memory and 2 GB of disk.
#
# CDXC:Release 2026-12-28 DECISION: the user wants the Mac download packed tightly behind a small installer ("Yes, build and test it"), offers it from 15.0.0 on only once its test has passed, and leaves that test to agents ("do test on mac14 please i dont want to test aything manually im tired u handle it"). So it is made after a release is out, by a workflow no release waits for (release-mac-installer.yml), and a second start of that workflow puts the tested file on the page. This replaces the opt-in release phase of 2026-12-26.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$SCRIPT_DIR/common.sh"
source "$SCRIPT_DIR/macos-dmg.sh"
source "$SCRIPT_DIR/retry.sh"
REPO_ROOT="$(release_gpui_repo_root)"
SIGNING_IDENTITY="${GHOSTEX_CODE_SIGN_IDENTITY:-Developer ID Application: Mohamad Youssef (KTKP595G3B)}"
export GHOSTEX_NOTARY_PROFILE="${GHOSTEX_NOTARY_PROFILE:-notarytool-profile}"
CRATE="$REPO_ROOT/apps/mac-installer"
CRATE_OUT="$CRATE/target/aarch64-apple-darwin/release"
NAME="Install Ghostex"

VERSION="${1:-}"
release_gpui_require_version "$VERSION"
for tool in cargo codesign gh hdiutil plutil python3 xcrun; do
	release_gpui_require_command "$tool"
done

WORK_ROOT="$REPO_ROOT/build/release-gpui/macos-installer.noindex"
mkdir -p "$WORK_ROOT"
WORK="$(mktemp -d "$WORK_ROOT/work-XXXXXX")"
STAGE="$WORK/stage"
RW_IMAGE="$WORK/image.rw.dmg"
SOURCE_MOUNT=""
cleanup() {
	release_gpui_dmg_layout_cleanup "$STAGE" "$RW_IMAGE"
	if [[ -n "$SOURCE_MOUNT" ]]; then
		release_gpui_forget_mounted_app "$SOURCE_MOUNT"
		hdiutil detach -quiet "$SOURCE_MOUNT" 2>/dev/null || true
	fi
	rm -rf "$WORK"
}
trap cleanup EXIT

# tar carries no extended attributes, and a signature kept in one would be lost. macOS adds com.apple.provenance by itself.
require_no_extended_attributes() {
	local found
	found="$(/usr/bin/xattr -r "$1" | grep -v 'com.apple.provenance' || true)"
	[[ -z "$found" ]] || {
		printf 'The app has extended attributes the installer would lose:\n%s\n' "$found" >&2
		exit 1
	}
}

write_info_plist() {
	local plist="$1" app_plist="$2" unpacked_bytes="$3"
	cat >"$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleExecutable</key>
	<string>$NAME</string>
	<key>CFBundleIconFile</key>
	<string>AppIcon</string>
	<key>CFBundleIdentifier</key>
	<string>com.madda.ghostex.installer</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>$NAME</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$(plutil -extract CFBundleShortVersionString raw "$app_plist")</string>
	<key>CFBundleVersion</key>
	<string>$(plutil -extract CFBundleVersion raw "$app_plist")</string>
	<key>GhostexUnpackedBytes</key>
	<string>$unpacked_bytes</string>
	<key>LSMinimumSystemVersion</key>
	<string>$(plutil -extract LSMinimumSystemVersion raw "$app_plist")</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSPrincipalClass</key>
	<string>NSApplication</string>
</dict>
</plist>
EOF
	plutil -lint "$plist" >/dev/null
}

build() {
	local source_app="$1" dmg="$2"
	local app="$WORK/Ghostex.app" installer="$STAGE/$NAME.app" check="$WORK/check" unpacked_bytes submission
	[[ -d "$source_app" ]] || {
		echo "Ghostex.app is missing: $source_app" >&2
		exit 1
	}
	[[ "$(plutil -extract CFBundleShortVersionString raw "$source_app/Contents/Info.plist")" == "$VERSION" ]] || {
		echo "$source_app is not Ghostex $VERSION" >&2
		exit 1
	}

	# A copy, so stapling never touches the app the release is made of.
	ditto "$source_app" "$app"
	codesign --verify --deep --strict "$app"
	require_no_extended_attributes "$app"
	release_gpui_retry 3 15 -- xcrun stapler staple "$app"
	xcrun stapler validate "$app"

	(
		cd "$CRATE"
		cargo build --release --locked --target aarch64-apple-darwin
	)
	mkdir -p "$installer/Contents/MacOS" "$installer/Contents/Resources" "$check"
	cp "$CRATE_OUT/ghostex-mac-installer" "$installer/Contents/MacOS/$NAME"
	python3 "$REPO_ROOT/apps/desktop/scripts/write-macos-icns.py" --max-size 256 \
		"$REPO_ROOT/apps/desktop/resources/AppIcon.appiconset" "$installer/Contents/Resources/AppIcon.icns"
	unpacked_bytes="$("$CRATE_OUT/ghostex-mac-installer-pack" "$app" "$installer/Contents/Resources/Ghostex.tar.xz" |
		awk '$1 == "unpacked-bytes" { print $2 }')"
	[[ "$unpacked_bytes" =~ ^[0-9]+$ ]] || {
		echo "The packer did not say how large the unpacked app is" >&2
		exit 1
	}
	write_info_plist "$installer/Contents/Info.plist" "$app/Contents/Info.plist" "$unpacked_bytes"
	/usr/bin/xattr -cr "$installer"
	codesign --force --options runtime --pagesize 16384 --timestamp --sign "$SIGNING_IDENTITY" "$installer"
	codesign --verify --deep --strict --verbose=2 "$installer"

	# What people will get, unpacked by the finished installer itself, which also checks the app's signature.
	"$installer/Contents/MacOS/$NAME" --check "$check"
	codesign --verify --deep --strict "$check/Ghostex.app"
	xcrun stapler validate "$check/Ghostex.app"
	rm -rf "$check" "$app"

	mkdir -p "$(dirname "$dmg")"
	release_gpui_build_dmg "$STAGE" "$RW_IMAGE" "$dmg" installer-background.tiff "$NAME"
	release_gpui_assert_dmg_budget "$dmg"

	submission="$("$SCRIPT_DIR/macos-notary.sh" submit "$VERSION" "$dmg" "$WORK/submission.json" | tail -n 1)"
	"$SCRIPT_DIR/macos-notary.sh" poll "$VERSION" "$dmg" "$submission"
	printf 'Built the Mac installer: %s\n' "$dmg"
}

OUT="$REPO_ROOT/build/release-gpui/$VERSION/macos-installer"
PUBLISHED_NAME="ghostex-$VERSION-arm64.dmg"
PUBLISHED="$OUT/$PUBLISHED_NAME"
mkdir -p "$OUT"
release_gpui_retry 4 5 -- gh release download "v$VERSION" --repo maddada/Ghostex --pattern "$PUBLISHED_NAME" --dir "$OUT" --clobber
EXPECTED="$(gh api "repos/maddada/Ghostex/releases/tags/v$VERSION" --jq ".assets[] | select(.name == \"$PUBLISHED_NAME\") | .digest")"
[[ "sha256:$(shasum -a 256 "$PUBLISHED" | cut -d' ' -f1)" == "$EXPECTED" ]] || {
	echo "$PUBLISHED_NAME is not the file on the release page ($EXPECTED)" >&2
	exit 1
}
# Kept beside the installer: add-mac-installer.mjs refuses when the page has another Mac app by then.
printf '%s\n' "$EXPECTED" >"$OUT/made-from.txt"
gh attestation verify "$PUBLISHED" --repo maddada/Ghostex \
	--signer-workflow maddada/Ghostex/.github/workflows/release-gpui-macos.yml
xcrun stapler validate "$PUBLISHED"
SOURCE_MOUNT="$WORK/published"
mkdir "$SOURCE_MOUNT"
hdiutil attach -quiet -nobrowse -noautoopen -readonly -mountpoint "$SOURCE_MOUNT" "$PUBLISHED"
build "$SOURCE_MOUNT/Ghostex.app" "$OUT/ghostex-$VERSION-arm64-installer.dmg"
