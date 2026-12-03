#!/usr/bin/env bash
# Builds one platform's code-grammars component archive: the shared library with the tree-sitter
# grammars of the ten heaviest languages (src/lib.rs) and `code-grammars.json` naming it. The
# desktop downloads it the first time a file, chat fence or diff needs one of those languages
# (apps/desktop/src/app/native_docs/code_grammars.rs).
#
# Code signing, because the desktop loads the library into its own process:
# - macOS (--sign-identity): the Developer ID that signs Ghostex.app. Hardened-runtime library
#   validation refuses a dylib from any other team, so the team is checked like the CEF framework's
#   (apps/desktop/scripts/build-macos-app.sh).
# - Windows (--certum): Certum, like every other Ghostex binary (tooling/release-gpui/certum-sign.ps1,
#   after certum-simplysign-login.ps1 -Login).
# Where the library can run here, it is loaded with the desktop's tree-sitter and every query is
# compiled (src/check.rs) before anything is archived.
#
# Usage: tooling/code-grammars/build-component.sh --platform <darwin-arm64|darwin-x64|linux-x64|linux-arm64|windows-x64|windows-arm64>
#        --out <dir> [--sign-identity <identity>] [--certum]
# Prints the archive path. Writes <archive>.sha256 beside it.
#
# Local builds: `--stage-only <dir>` builds the library and puts the component's files straight
# into <dir> (replacing it), with no check and no archive. Each platform's build script does this in
# its local branch, so a `cargo xtask start` build colours these languages with nothing to download
# (CDXC:Highlighting 2026-12-03 in apps/desktop/src/app/native_docs/code_grammars.rs).
# `--library <file>` takes a library built elsewhere instead of running cargo (the WSL Windows
# build compiles it with the Windows toolchain in its own batch).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
platform=""
out=""
sign_identity=""
certum=0
stage_only=""
prebuilt=""
while [ $# -gt 0 ]; do
  case "$1" in
    --platform) platform="$2"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    --stage-only) stage_only="$2"; shift 2 ;;
    --library) prebuilt="$2"; shift 2 ;;
    --sign-identity) sign_identity="$2"; shift 2 ;;
    --certum) certum=1; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
[ -n "$platform" ] && { [ -n "$out" ] || [ -n "$stage_only" ]; } ||
  { echo "--platform and --out (or --stage-only) are required" >&2; exit 2; }

tar_mode=()
check=code-grammars-check
case "$platform" in
  darwin-arm64) target=aarch64-apple-darwin; library=libghostex_code_grammars.dylib ;;
  darwin-x64) target=x86_64-apple-darwin; library=libghostex_code_grammars.dylib ;;
  # glibc, not musl: the library loads into the desktop, which links glibc. Built on the desktop's
  # own Linux runners (ubuntu-22.04, glibc 2.35), so it needs no newer glibc than the app does.
  linux-x64) target=x86_64-unknown-linux-gnu; library=libghostex_code_grammars.so ;;
  linux-arm64) target=aarch64-unknown-linux-gnu; library=libghostex_code_grammars.so ;;
  windows-x64) target=x86_64-pc-windows-msvc; library=ghostex_code_grammars.dll; check=code-grammars-check.exe; tar_mode=(--windows-component) ;;
  windows-arm64) target=aarch64-pc-windows-msvc; library=ghostex_code_grammars.dll; check=code-grammars-check.exe; tar_mode=(--windows-component) ;;
  *) echo "unknown platform: $platform" >&2; exit 2 ;;
esac

component_version="$(node "$root/tooling/code-grammars/component-identity.mjs")"
archive_name="code-grammars-$component_version-$platform.tar.gz"
pack_abi="$(sed -n 's/^pub const GRAMMAR_PACK_ABI: u32 = \([0-9]*\);/\1/p' "$root/tooling/code-grammars/src/lib.rs")"
[ -n "$pack_abi" ] || { echo "no GRAMMAR_PACK_ABI in tooling/code-grammars/src/lib.rs" >&2; exit 1; }

# The C compilers `cc` picks per target; MSVC's on Windows, the system's elsewhere.
target_dir="${CARGO_TARGET_DIR:-$root/build/code-grammars/target}"
if [ -n "$prebuilt" ]; then
  built="$prebuilt"
else
  (
    cd "$root/tooling/code-grammars"
    rustup target list --installed | grep -Fxq "$target" || rustup target add "$target"
    CARGO_TARGET_DIR="$target_dir" cargo build --release --locked --target "$target" --lib
  )
  built="$target_dir/$target/release/$library"
fi
[ -f "$built" ] || { echo "no library at $built" >&2; exit 1; }

work="$root/build/code-grammars/component/$platform"
stage="$work/stage"
rm -rf "$work"
mkdir -p "$stage"
cp "$built" "$stage/$library"
chmod 755 "$stage/$library"
cp "$root/tooling/code-grammars/NOTICE.md" "$stage/NOTICE.md"
node -e '
const fs = require("fs");
const [file, componentVersion, platform, library, packAbi] = process.argv.slice(1);
fs.writeFileSync(file, JSON.stringify({ componentVersion, platform, library, packAbi: Number(packAbi) }, null, 2) + "\n");
' "$stage/code-grammars.json" "$component_version" "$platform" "$library" "$pack_abi"

if [ -n "$stage_only" ]; then
  # A local build signs what it bundles with the app (macOS: codesign-gpui-app.sh signs every
  # dylib under Contents/Resources/Web), so the library goes in as built.
  rm -rf "$stage_only"
  mkdir -p "$(dirname "$stage_only")"
  cp -R "$stage" "$stage_only"
  rm -rf "$work"
  echo "$stage_only"
  exit 0
fi

if [[ "$platform" == darwin-* && -n "$sign_identity" ]]; then
  codesign --force --options runtime --timestamp --sign "$sign_identity" "$stage/$library"
  codesign --verify --strict --verbose=2 "$stage/$library"
  # The app's library validation takes only its own team's libraries.
  expected_team="$(printf '%s\n' "$sign_identity" | sed -n 's/.*(\([A-Z0-9]\{10\}\)).*/\1/p')"
  actual_team="$(codesign -dv --verbose=4 "$stage/$library" 2>&1 | sed -n 's/^TeamIdentifier=//p')"
  if [ -n "$expected_team" ] && [ "$actual_team" != "$expected_team" ]; then
    echo "$library is signed by team '$actual_team', not Ghostex's '$expected_team'" >&2
    exit 1
  fi
fi
if [[ "$platform" == windows-* && "$certum" == 1 ]]; then
  pwsh -NoProfile -File "$root/tooling/release-gpui/certum-sign.ps1" -Path "$stage/$library"
fi

# Load what was built (signed, as it ships) with the desktop's tree-sitter when this machine can.
host_os="$(uname -s | tr '[:upper:]' '[:lower:]')"
case "$host_os" in mingw* | msys* | cygwin*) host_os=windows ;; esac
host_arch="$(uname -m)"
case "$host_arch" in x86_64 | amd64) host_arch=x64 ;; aarch64 | arm64) host_arch=arm64 ;; esac
if [ "$host_os-$host_arch" = "$platform" ]; then
  (
    cd "$root/tooling/code-grammars"
    CARGO_TARGET_DIR="$target_dir" cargo build --release --locked --target "$target" --features check --bin code-grammars-check
  )
  "$target_dir/$target/release/$check" "$stage/$library"
fi

mkdir -p "$out"
"$root/tooling/release-gpui/create-deterministic-tar.sh" "$stage" "$out/$archive_name" ${tar_mode[@]+"${tar_mode[@]}"}
if command -v sha256sum >/dev/null 2>&1; then
  sha="$(sha256sum "$out/$archive_name" | awk '{print $1}')"
else
  sha="$(shasum -a 256 "$out/$archive_name" | awk '{print $1}')"
fi
printf '%s  %s\n' "$sha" "$archive_name" >"$out/$archive_name.sha256"
echo "$out/$archive_name"
