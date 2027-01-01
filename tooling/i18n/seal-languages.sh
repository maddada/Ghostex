#!/usr/bin/env bash
# Records the published language files (one component per language, platform `any`) into a
# components manifest, right before a release build seals its on-demand-resources.json. Runs only
# when GHOSTEX_LANGUAGES_SEAL=1 (the release workflows set it), so local builds never wait on GitHub
# and carry their own copy instead (apps/desktop/scripts/build-macos-app.sh).
#
# CDXC:Languages 2026-12-03 DECISION: the user picked "Where the computer language files live:
# components repo (the existing on-demand components repository, signed like CEF/code-server)".
# The release seals each file's size, SHA-256 and Ghostex's signature, and gxserver refuses a
# mismatch (server/src/languages.rs).
#
# Usage: tooling/i18n/seal-languages.sh <components.json>
# Env:   GHOSTEX_LANGUAGES_SEAL=1                 turn it on
#        GHOSTEX_LANGUAGES_WAIT_SECONDS (1800)    how long to wait for release-gpui-languages.yml
#        GHOSTEX_LANGUAGES_OPTIONAL=1             a build-only run: skip a language that is not published
set -euo pipefail

[ "${GHOSTEX_LANGUAGES_SEAL:-0}" = 1 ] || exit 0
manifest="$1"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
repo="$(node "$root/tooling/release-gpui/components-repo.mjs")"
# CDXC:Release 2026-12-27 WHY:
# A build-only run passes publish: false and sets GHOSTEX_LANGUAGES_OPTIONAL=1, so
# unpublished tags never appear during the run; waiting 1800s per component
# added 30-90 minutes of pure sleep (run 52119867116). Check once when optional;
# real releases keep the 1800s wait.
default_wait=1800
[ "${GHOSTEX_LANGUAGES_OPTIONAL:-0}" = 1 ] && default_wait=0
wait_seconds="${GHOSTEX_LANGUAGES_WAIT_SECONDS:-$default_wait}"
deadline=$((SECONDS + wait_seconds))
# `<component> <version>` per language; fails the build when two sentences share a short id.
versions="$(node "$root/tooling/i18n/build-language-files.mjs" --versions)"
while read -r component version; do
	tag="$component-$version"
	asset="$component-$version-any.tar.gz"
	published=1
	until gh release view "$tag" --repo "$repo" --json assets --jq '.assets[].name' 2>/dev/null | grep -Fxq "$asset.sha256"; do
		if ((SECONDS >= deadline)); then
			if [ "${GHOSTEX_LANGUAGES_OPTIONAL:-0}" = 1 ]; then
				echo "$tag/$asset is not published; this build ships without it (English stays)."
				published=0
				break
			fi
			echo "Language file $tag/$asset was not published within ${wait_seconds}s (release-gpui-languages.yml)." >&2
			exit 1
		fi
		sleep 20
	done
	[ "$published" = 1 ] || continue
	asset_dir="$root/build/on-demand-components/$component-any"
	mkdir -p "$asset_dir"
	node "$root/tooling/release-gpui/publish-component.mjs" \
		--reuse-published \
		--metadata-only \
		--require-sha256-sidecars \
		--component "$component" \
		--version "$version" \
		--platform any \
		--asset-dir "$asset_dir" \
		--output "$manifest"
	echo "Sealed $component $version."
done <<<"$versions"
