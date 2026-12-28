#!/usr/bin/env bash
# The code-colouring languages the app used to build in (tooling/code-grammars-common), as one
# library with the `code-grammars.json` the desktop's loader reads
# (apps/desktop/src/app/native_docs/code_grammars.rs).
# Where the library can run here, it is loaded with the desktop's tree-sitter and every query is
# compiled before it is packed (tooling/code-grammars/src/check.rs).
# Usage: code-grammars-common.sh <platform> <folder to fill> <part version>
# `GHOSTEX_CODE_GRAMMARS_COMMON_LIBRARY` names a library built elsewhere, as the Windows builds do.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
platform="$1"
stage="$2"
version="$3"
crate="$root/tooling/code-grammars-common"
check=code-grammars-check
case "$platform" in
darwin-arm64) target=aarch64-apple-darwin; library=libghostex_code_grammars_common.dylib ;;
darwin-x64) target=x86_64-apple-darwin; library=libghostex_code_grammars_common.dylib ;;
linux-x64) target=x86_64-unknown-linux-gnu; library=libghostex_code_grammars_common.so ;;
linux-arm64) target=aarch64-unknown-linux-gnu; library=libghostex_code_grammars_common.so ;;
windows-x64) target=x86_64-pc-windows-msvc; library=ghostex_code_grammars_common.dll; check=code-grammars-check.exe ;;
windows-arm64) target=aarch64-pc-windows-msvc; library=ghostex_code_grammars_common.dll; check=code-grammars-check.exe ;;
*) echo "The code colours are not built for $platform" >&2; exit 2 ;;
esac

built="${GHOSTEX_CODE_GRAMMARS_COMMON_LIBRARY:-}"
if [[ -z "$built" ]]; then
	# From its own folder, for its pinned Rust and its .cargo/config.toml.
	cd "$crate"
	export CARGO_TARGET_DIR="$root/build/code-grammars/common-target"
	rustup target list --installed | grep -Fxq "$target" || rustup target add "$target"
	cargo build --release --locked --target "$target" --lib
	built="$CARGO_TARGET_DIR/$target/release/$library"
	if [[ "$(rustc -vV | sed -n 's/^host: //p')" == "$target" ]]; then
		cargo build --release --locked --target "$target" --features check --bin code-grammars-check
		"$CARGO_TARGET_DIR/$target/release/$check" "$built"
	fi
fi
cp "$built" "$stage/$library"
chmod 755 "$stage/$library"
cp "$crate/NOTICE.md" "$stage/NOTICE.md"
abi="$(sed -n 's/^pub const GRAMMAR_PACK_ABI: u32 = \([0-9]*\);.*/\1/p' "$crate/src/lib.rs")"
printf '{\n  "componentVersion": "%s",\n  "platform": "%s",\n  "library": "%s",\n  "packAbi": %s\n}\n' \
	"$version" "$platform" "$library" "$abi" >"$stage/code-grammars.json"
