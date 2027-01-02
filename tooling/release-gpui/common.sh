#!/usr/bin/env bash
set -euo pipefail

release_gpui_repo_root() {
	if [[ -n "${GHOSTEX_RELEASE_REPO_ROOT:-}" ]]; then
		cd "$GHOSTEX_RELEASE_REPO_ROOT" && pwd
		return
	fi
	cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd
}

release_gpui_require_version() {
	local version="${1:-}"
	if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
		echo "Version must be MAJOR.MINOR.PATCH, got: ${version:-<empty>}" >&2
		exit 2
	fi
}

release_gpui_build_number() {
	local version="$1"
	local major minor patch
	IFS=. read -r major minor patch <<<"$version"
	printf '%d\n' "$((10#$major * 10000 + 10#$minor * 100 + 10#$patch))"
}

release_gpui_default_output() {
	local repo_root="$1"
	local version="$2"
	local platform="$3"
	printf '%s/build/release-gpui/%s/%s\n' "$repo_root" "$version" "$platform"
}

release_gpui_prepare_output() {
	local repo_root="$1"
	local output="$2"
	case "$output" in
	"$repo_root"/build/release-gpui/*) ;;
	*)
		echo "Release output must stay under $repo_root/build/release-gpui: $output" >&2
		exit 2
		;;
	esac
	rm -rf "$output"
	mkdir -p "$output"
}

release_gpui_sha256() {
	local file="$1"
	if command -v shasum >/dev/null 2>&1; then
		shasum -a 256 "$file" | awk '{print $1}'
	else
		sha256sum "$file" | awk '{print $1}'
	fi
}

# CDXC:Release 2026-12-26 WHY: enforce per-download size ceilings on every platform
# from tooling/release-gpui/size-budgets.json instead of the stale 300 MiB macOS-only DMG check.
# The 2 MB per-release growth check runs at publish time (assemble.mjs, amend-existing.mjs)
# once the previous stable release's sizes are compared.
release_gpui_assert_size_budget() {
	local file="$1"
	local script_dir
	script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
	node "$script_dir/size-guard.mjs" check-file "$file"
}

# Names large data that sits in a program more than once (CDXC:Build in size-guard.mjs). Only a
# notice: it never stops a release.
release_gpui_report_repeated_data() {
	local program="$1"
	local script_dir
	script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
	node "$script_dir/size-guard.mjs" check-repeats "$program" ||
		echo "Could not look for repeated data in $program" >&2
}

release_gpui_assert_dmg_budget() {
	release_gpui_assert_size_budget "$1"
}

# CDXC:Release 2026-08-13:
# Every producing job also emits the per-product provenance record next to its
# manifest, so the publisher can cross-check plan <-> manifest <-> provenance
# instead of trusting a hand-written duplicate. It runs only when the job was
# handed a resolved plan, and only for platforms the plan actually names, so
# intermediate manifests (macos-arm64-signed) and local runs are unaffected.
release_gpui_write_provenance() {
	local output="$1"
	if [[ -z "${GHOSTEX_RELEASE_PLAN:-}${GHOSTEX_RELEASE_PLAN_FILE:-}" ]]; then
		return 0
	fi
	local script_dir
	script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
	node "$script_dir/write-provenance.mjs" --dir "$output" --if-planned
}

release_gpui_write_manifest() {
	local output="$1"
	local platform="$2"
	local version="$3"
	shift 3
	local manifest="$output/manifest.json"
	RELEASE_GPUI_MANIFEST_PLATFORM="$platform" \
		RELEASE_GPUI_MANIFEST_VERSION="$version" \
		RELEASE_GPUI_MANIFEST_OUTPUT="$output" \
		RELEASE_GPUI_MANIFEST_SOURCE_SHA="${GHOSTEX_RELEASE_SOURCE_SHA:-}" \
		RELEASE_GPUI_MANIFEST_SOURCE_KIND="${GHOSTEX_RELEASE_SOURCE_KIND:-}" \
		RELEASE_GPUI_MANIFEST_APPLICATION_ID="${GHOSTEX_RELEASE_APPLICATION_ID:-}" \
		RELEASE_GPUI_MANIFEST_WORKFLOW_SHA="${GHOSTEX_RELEASE_WORKFLOW_SHA:-}" \
		RELEASE_GPUI_MANIFEST_WORKFLOW_RUN_ID="${GITHUB_RUN_ID:-}" \
		node - "$@" <<'JS'
const { createHash } = require("node:crypto");
const { readFileSync, statSync, writeFileSync } = require("node:fs");
const { basename, join } = require("node:path");

const output = process.env.RELEASE_GPUI_MANIFEST_OUTPUT;
const platform = process.env.RELEASE_GPUI_MANIFEST_PLATFORM;
const artifacts = process.argv.slice(2).map((file) => {
  const bytes = readFileSync(file);
  return {
    name: basename(file),
    sha256: createHash("sha256").update(bytes).digest("hex"),
    size: statSync(file).size,
  };
});
writeFileSync(join(output, "manifest.json"), `${JSON.stringify({
  artifacts,
  application_id: process.env.RELEASE_GPUI_MANIFEST_APPLICATION_ID || undefined,
  platform,
  schemaVersion: 1,
  source_kind: process.env.RELEASE_GPUI_MANIFEST_SOURCE_KIND || undefined,
  source_sha: process.env.RELEASE_GPUI_MANIFEST_SOURCE_SHA || undefined,
  version: process.env.RELEASE_GPUI_MANIFEST_VERSION,
  workflow_run_id: process.env.RELEASE_GPUI_MANIFEST_WORKFLOW_RUN_ID
    ? Number(process.env.RELEASE_GPUI_MANIFEST_WORKFLOW_RUN_ID)
    : undefined,
  workflow_sha: process.env.RELEASE_GPUI_MANIFEST_WORKFLOW_SHA || undefined,
}, null, 2)}\n`);
const architecture = {
  android: "universal",
  "gxserver-linux-x64": "x86_64",
  "gxserver-linux-arm64": "aarch64",
  "macos-arm64": "arm64",
  "macos-arm64-signed": "arm64",
}[platform] || "unknown";
const primary = artifacts.length === 1 ? artifacts[0] : {};
writeFileSync(join(output, "metadata.json"), `${JSON.stringify({
  architecture,
  artifacts,
  application_id: process.env.RELEASE_GPUI_MANIFEST_APPLICATION_ID || undefined,
  created_at: new Date().toISOString(),
  package: platform,
  schemaVersion: 1,
  source_kind: process.env.RELEASE_GPUI_MANIFEST_SOURCE_KIND || undefined,
  ...primary,
  source_sha: process.env.RELEASE_GPUI_MANIFEST_SOURCE_SHA || undefined,
  version: process.env.RELEASE_GPUI_MANIFEST_VERSION,
  workflow_run_id: process.env.RELEASE_GPUI_MANIFEST_WORKFLOW_RUN_ID
    ? Number(process.env.RELEASE_GPUI_MANIFEST_WORKFLOW_RUN_ID)
    : undefined,
  workflow_sha: process.env.RELEASE_GPUI_MANIFEST_WORKFLOW_SHA || undefined,
}, null, 2)}\n`);
JS
	release_gpui_write_provenance "$output"
}

# CDXC:Release 2026-10-19 WHY:
# The Linux desktop packages are built natively on an x64 runner and on an ARM64
# runner (ubuntu-24.04-arm), never cross-compiled, so the host CPU names the
# package architecture. Release names follow linux-x64: "x64"/"arm64" in product
# ids and tarballs, amd64/arm64 for Debian, x86_64/aarch64 for RPM.
release_gpui_linux_arch() {
	case "$(uname -m)" in
	x86_64) printf 'x64\n' ;;
	aarch64 | arm64) printf 'arm64\n' ;;
	*)
		echo "Linux release packaging supports x86_64 and aarch64 hosts, not $(uname -m)" >&2
		exit 1
		;;
	esac
}

release_gpui_linux_deb_arch() {
	case "$1" in
	x64) printf 'amd64\n' ;;
	arm64) printf 'arm64\n' ;;
	*) echo "Unknown Linux package architecture: $1" >&2; exit 2 ;;
	esac
}

release_gpui_linux_rpm_arch() {
	case "$1" in
	x64) printf 'x86_64\n' ;;
	arm64) printf 'aarch64\n' ;;
	*) echo "Unknown Linux package architecture: $1" >&2; exit 2 ;;
	esac
}

# CDXC:OsIntegration 2026-11-30 WHY: a Ghostex.app on a mounted DMG gets registered with LaunchServices when
# anything inspects it (codesign, the Finder layout), and the entry outlives the mount: 33 release checks left
# "Ghostex.app" entries under ghostex-dmg-mounts.noindex/verify-*, each claiming the installed app's documents
# and ghostex://. Unregister the app before detaching, while its path still resolves. Best effort.
release_gpui_forget_mounted_app() {
	local lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
	[[ -x "$lsregister" ]] || return 0
	local app
	for app in "$1/Ghostex.app" "$1/Install Ghostex.app"; do
		[[ ! -d "$app" ]] || "$lsregister" -u "$app" >/dev/null 2>&1 || true
	done
}

release_gpui_require_command() {
	local command_name="$1"
	command -v "$command_name" >/dev/null 2>&1 || {
		echo "Required command is missing: $command_name" >&2
		exit 1
	}
}
