#!/usr/bin/env bash
# Packs one platform's Easy Connect helper component: the prebuilt static tailcat the gxserver
# Linux package carries (server/package-remote-linux.mjs) and `tailcat-component.json` naming it.
# A Linux desktop package no longer ships that tailcat; gxserver downloads this archive the first
# time Easy Connect needs it (CDXC:RemotePairing 2026-12-03 in server/src/tailcat/install.rs).
#
# The component version is the pinned tailcat version plus the start of the binary's SHA-256, so
# an archive name always means the same bytes: a release that builds the same helper again finds
# its tag already published (publish-component.mjs no-ops), and a helper that builds differently
# gets a new tag instead of colliding with the published one.
#
# Usage: tooling/tailcat/build-component.sh --platform <linux-x64|linux-arm64> --binary <tailcat> --out <dir>
# Prints the component version. Writes <dir>/tailcat-<version>-<platform>.tar.xz (or .tar.gz,
# component-archive-name.mjs) and its .sha256.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
platform=""
binary=""
out=""
while [ $# -gt 0 ]; do
	case "$1" in
	--platform) platform="$2"; shift 2 ;;
	--binary) binary="$2"; shift 2 ;;
	--out) out="$2"; shift 2 ;;
	*) echo "unknown argument: $1" >&2; exit 2 ;;
	esac
done
[ -n "$platform" ] && [ -n "$binary" ] && [ -n "$out" ] || {
	echo "--platform, --binary and --out are required" >&2
	exit 2
}
case "$platform" in
linux-x64 | linux-arm64) ;;
*) echo "the tailcat component is built for linux-x64 and linux-arm64 only, not $platform" >&2; exit 2 ;;
esac
[ -x "$binary" ] || { echo "no executable tailcat at $binary" >&2; exit 1; }

tailcat_version="$(cd "$root" && node --input-type=module -e 'import { TOOLCHAIN } from "./tooling/release-gpui/product-inputs.mjs"; process.stdout.write(TOOLCHAIN.tailcat)')"
[[ "$tailcat_version" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
	echo "TOOLCHAIN.tailcat in product-inputs.mjs is not a tailcat version: $tailcat_version" >&2
	exit 1
}
grep -Fq "\"$tailcat_version\"" "$root/server/src/tailcat/install.rs" || {
	echo "server/src/tailcat/install.rs (TAILCAT_VERSION) does not pin $tailcat_version like product-inputs.mjs" >&2
	exit 1
}

# The archive runs on the platform it names; check its version when that is this machine.
host_arch="$(uname -m)"
case "$host_arch" in x86_64 | amd64) host_arch=x64 ;; aarch64 | arm64) host_arch=arm64 ;; esac
if [ "$(uname -s)" = Linux ] && [ "linux-$host_arch" = "$platform" ]; then
	reported="$("$binary" version | head -n 1)"
	[ "$reported" = "$tailcat_version" ] || {
		echo "$binary reports '$reported', not the pinned $tailcat_version" >&2
		exit 1
	}
fi

binary_sha="$(sha256sum "$binary" | awk '{print $1}')"
component_version="$tailcat_version-${binary_sha:0:12}"
archive_name="$(node "$root/tooling/release-gpui/component-archive-name.mjs" tailcat "$component_version" "$platform")"

work="$(mktemp -d "${TMPDIR:-/tmp}/ghostex-tailcat-component.XXXXXX")"
trap 'rm -rf "$work"' EXIT
stage="$work/stage"
mkdir -p "$stage"
cp "$binary" "$stage/tailcat"
chmod 755 "$stage/tailcat"
node -e '
const fs = require("fs");
const [file, componentVersion, platform, tailcatVersion] = process.argv.slice(1);
fs.writeFileSync(file, JSON.stringify({ componentVersion, platform, binary: "tailcat", tailcatVersion }, null, 2) + "\n");
' "$stage/tailcat-component.json" "$component_version" "$platform" "$tailcat_version"

mkdir -p "$out"
"$root/tooling/release-gpui/create-deterministic-tar.sh" "$stage" "$out/$archive_name" >&2
sha="$(sha256sum "$out/$archive_name" | awk '{print $1}')"
printf '%s  %s\n' "$sha" "$archive_name" >"$out/$archive_name.sha256"
printf '%s\n' "$component_version"
