#!/usr/bin/env bash
# What draws Mermaid diagrams and maths formulas (tooling/diagrams-maths), as the library the desktop
# loads (apps/desktop/src/app/drawings.rs). Where a part built for a release can run here, it draws
# one of each before it is packed.
# Usage: diagrams-maths.sh <platform> <folder to fill> <part version, or "local">
# `GHOSTEX_DIAGRAMS_MATHS_LIBRARY` names a library built elsewhere, as the Windows builds do.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
platform="$1"
stage="$2"
version="$3"
crate="$root/tooling/diagrams-maths"
check=diagrams-maths-check
case "$platform" in
darwin-arm64) target=aarch64-apple-darwin; library=libghostex_diagrams_maths.dylib ;;
darwin-x64) target=x86_64-apple-darwin; library=libghostex_diagrams_maths.dylib ;;
linux-x64) target=x86_64-unknown-linux-gnu; library=libghostex_diagrams_maths.so ;;
linux-arm64) target=aarch64-unknown-linux-gnu; library=libghostex_diagrams_maths.so ;;
windows-x64) target=x86_64-pc-windows-msvc; library=ghostex_diagrams_maths.dll; check=diagrams-maths-check.exe ;;
windows-arm64) target=aarch64-pc-windows-msvc; library=ghostex_diagrams_maths.dll; check=diagrams-maths-check.exe ;;
*) echo "Diagrams and maths are not built for $platform" >&2; exit 2 ;;
esac

built="${GHOSTEX_DIAGRAMS_MATHS_LIBRARY:-}"
if [[ -z "$built" ]]; then
	# From its own folder, for its pinned Rust and its .cargo/config.toml.
	cd "$crate"
	export CARGO_TARGET_DIR="$root/build/diagrams-maths-target"
	rustup target list --installed | grep -Fxq "$target" || rustup target add "$target"
	cargo build --release --locked --target "$target" --lib
	built="$CARGO_TARGET_DIR/$target/release/$library"
	if [[ "$version" != local && "$(rustc -vV | sed -n 's/^host: //p')" == "$target" ]]; then
		cargo build --release --locked --target "$target" --features check --bin diagrams-maths-check
		"$CARGO_TARGET_DIR/$target/release/$check" "$built"
	fi
fi
cp "$built" "$stage/$library"
chmod 755 "$stage/$library"
cp "$crate/NOTICE.md" "$stage/NOTICE.md"
