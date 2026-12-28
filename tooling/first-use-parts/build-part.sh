#!/usr/bin/env bash
# Builds one first-use part for one platform: its files (recipes/<part>.sh), signed the way the app's
# own programs are, with a `part.json` that says what it is, packed as a deterministic .tar.xz with
# a .sha256 beside it. Prints the archive's path.
#
# Signing (nothing is signed without its option):
# - macOS, --sign-identity: Developer ID with the hardened runtime, through the app's own recipe
#   (apps/desktop/scripts/codesign-gpui-app.sh --part). --notarize also sends every app bundle to
#   Apple and staples the answer, so macOS trusts it on its own, outside the notarized DMG.
# - Windows, --certum: every program and library (tooling/release-gpui/certum-sign.ps1).
#
# Usage: build-part.sh <part> <platform> --out <folder> [--sign-identity <identity>] [--notarize] [--certum]
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
part="${1:?part}"
platform="${2:?platform}"
shift 2
out=""
sign_identity=""
notarize=0
certum=0
while [[ $# -gt 0 ]]; do
	case "$1" in
	--out) out="$2"; shift 2 ;;
	--sign-identity) sign_identity="$2"; shift 2 ;;
	--notarize) notarize=1; shift ;;
	--certum) certum=1; shift ;;
	*) echo "Unknown option: $1" >&2; exit 2 ;;
	esac
done
[[ -n "$out" ]] || { echo "--out is required" >&2; exit 2; }

version="$(node "$here/parts.mjs" version "$part")"
archive="$(node "$here/parts.mjs" archive "$part" "$platform")"
stage="$root/build/first-use-parts/$part-$platform"
rm -rf "$stage"
mkdir -p "$stage" "$out"
# What a build says goes to the error stream: the path is this script's only output.
"$here/recipes/$part.sh" "$platform" "$stage" "$version" >&2

node -e '
const [file, part, contract, version, platform] = process.argv.slice(1);
require("node:fs").writeFileSync(file, `${JSON.stringify({ part, contract, version, platform }, null, 2)}\n`);
' "$stage/part.json" "$part" "$(node "$here/parts.mjs" contract "$part")" "$version" "$platform"

if [[ "$platform" == darwin-* && -n "$sign_identity" ]]; then
	GHOSTEX_GPUI_SIGN_IDENTITY="$sign_identity" "$root/apps/desktop/scripts/codesign-gpui-app.sh" --part "$stage" >&2
	if [[ "$notarize" == 1 ]]; then
		notary="$root/tooling/release-gpui/macos-notary.sh"
		for bundle in "$stage"/*.app; do
			[[ -d "$bundle" ]] || continue
			upload="$root/build/first-use-parts/$part-$platform.zip"
			ditto -c -k --keepParent "$bundle" "$upload"
			submission="$("$notary" submit 1.0.0 "$upload" "$upload.json" | tail -n 1)"
			"$notary" poll 1.0.0 "$upload" "$submission" "$bundle" >&2
			rm -f "$upload" "$upload.json"
		done
	fi
fi
if [[ "$platform" == windows-* && "$certum" == 1 ]]; then
	while IFS= read -r -d '' program; do
		pwsh -NoProfile -File "$root/tooling/release-gpui/certum-sign.ps1" -Path "$program" >&2
	done < <(find "$stage" -type f \( -name '*.exe' -o -name '*.dll' \) -print0)
fi

tar_mode=()
[[ "$platform" != windows-* ]] || tar_mode=(--windows-component)
"$root/tooling/release-gpui/create-deterministic-tar.sh" "$stage" "$out/$archive" ${tar_mode[@]+"${tar_mode[@]}"} >&2
(
	cd "$out"
	# From stdin, and the name written here: Git's sha256sum on Windows writes "*name", which the
	# publishing step and the app both refuse as another file's checksum.
	if command -v sha256sum >/dev/null 2>&1; then sha="$(sha256sum <"$archive")"; else sha="$(shasum -a 256 <"$archive")"; fi
	printf '%s  %s\n' "${sha%% *}" "$archive" >"$archive.sha256"
)
echo "$out/$archive"
