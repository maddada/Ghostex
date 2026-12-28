#!/usr/bin/env bash
# Sourced by the desktop build scripts; defines helpers only.

# CDXC:Build 2026-12-27 WHY:
# cef-dll-sys uses CEF_PATH/<CEF build>/ when that folder exists, and otherwise accepts any OLDER distribution that sits directly in CEF_PATH, so a cache kept across a CEF bump silently links the new bindings against the old CEF.
# So the build is fetched before cargo runs (fetch-cef.mjs, pinned in apps/desktop/cef-distribution.json) and everything is staged from the folder it names, exactly the CEF build the pinned cef-rs expects.
# It lives in `codecs` inside the cache folder: the cache is shared between worktrees and kept between releases, where a Ghostex from before 2026-12-27 still finds the official build under the same version number.
# SEE-ALSO: build-windows-app.ps1, which does the same without this file.
GHOSTEX_FETCH_CEF="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/fetch-cef.mjs"

# Exports CEF_PATH for cargo and sets CEF_DISTRIBUTION_DIR, the distribution to stage from.
# `cache` may already be an exported CEF_PATH: the app script calls the Rust one.
ghostex_prepare_cef() {
	local cache="$1" rust_target="$2"
	export CEF_PATH="${cache%/codecs}/codecs"
	CEF_DISTRIBUTION_DIR="$(node "$GHOSTEX_FETCH_CEF" --cache "$CEF_PATH" --target "$rust_target")"
}

# The CEF component's version: the CEF build plus the suffix of apps/desktop/cef-distribution.json,
# as apps/desktop/build.rs compiles it into the app.
ghostex_cef_component_version() {
	node -e '
		const { cefVersion, componentSuffix } = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8"));
		console.log(cefVersion.replace(/[^A-Za-z0-9._-]/g, "-") + componentSuffix);
	' "$(dirname "$GHOSTEX_FETCH_CEF")/../cef-distribution.json"
}
