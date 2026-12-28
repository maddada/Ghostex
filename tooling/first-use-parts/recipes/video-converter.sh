#!/usr/bin/env bash
# The converter for a Live page's videos on a Mac without ffmpeg (packages/video-convert), as one
# program with the licences of what is linked into it.
# Usage: video-converter.sh <platform> <folder to fill> [<part version>]
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
platform="$1"
stage="$2"
crate="$root/packages/video-convert"
case "$platform" in
darwin-arm64) target=aarch64-apple-darwin ;;
darwin-x64) target=x86_64-apple-darwin ;;
*) echo "The video converter is not built for $platform" >&2; exit 2 ;;
esac

# From its own folder, for its pinned Rust. cmake and make build libopus and libvpx.
cd "$crate"
export CARGO_TARGET_DIR="$root/build/video-converter-target"
rustup target list --installed | grep -Fxq "$target" || rustup target add "$target"
"${CARGO:-cargo}" build --release --locked --target "$target" --bin ghostex-video-convert
install -m 755 "$CARGO_TARGET_DIR/$target/release/ghostex-video-convert" "$stage/ghostex-video-convert"
install -m 644 "$crate/NOTICE.md" "$stage/NOTICE.md"
