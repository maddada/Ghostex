#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$SCRIPT_DIR/common.sh"
REPO_ROOT="$(release_gpui_repo_root)"
VERSION="${1:-}"
LINUX_ARCH="$(release_gpui_linux_arch)"
DEB_ARCH="$(release_gpui_linux_deb_arch "$LINUX_ARCH")"
OUTPUT="${2:-$(release_gpui_default_output "$REPO_ROOT" "$VERSION" "linux-deb-$LINUX_ARCH")}"
release_gpui_require_version "$VERSION"
release_gpui_require_command dpkg-deb
release_gpui_require_command ar
release_gpui_require_command xz
release_gpui_prepare_output "$REPO_ROOT" "$OUTPUT"

# CDXC:Release 2026-08-13: the release workflow stages the
# Linux payload once and produces both packages from that identical tree, so a
# caller that already ran linux-stage.sh passes the staged root in instead of
# paying for a second full cargo build.
PACKAGE_ROOT="${GHOSTEX_LINUX_PACKAGE_ROOT:-$REPO_ROOT/build/release-gpui/linux-deb-package-root}"
if [[ "${GHOSTEX_LINUX_PACKAGE_ROOT_READY:-0}" != "1" ]]; then
	"$SCRIPT_DIR/linux-stage.sh" "$VERSION" "$PACKAGE_ROOT"
fi
[[ -d "$PACKAGE_ROOT/opt/ghostex" ]] || {
	echo "Linux package root is not staged: $PACKAGE_ROOT" >&2
	exit 1
}
mkdir -p "$PACKAGE_ROOT/DEBIAN"
cat >"$PACKAGE_ROOT/DEBIAN/control" <<EOF
Package: ghostex
Version: $VERSION
Section: devel
Priority: optional
Architecture: $DEB_ARCH
Maintainer: Ghostex <support@ghostex.app>
Depends: ffmpeg, libasound2t64 | libasound2, libatk-bridge2.0-0t64 | libatk-bridge2.0-0, libatk1.0-0t64 | libatk1.0-0, libatspi2.0-0t64 | libatspi2.0-0, libc6, libcairo2, libcups2t64 | libcups2, libdbus-1-3, libdrm2, libexpat1, libfontconfig1, libgbm1, libglib2.0-0t64 | libglib2.0-0, libgtk-3-0t64 | libgtk-3-0, libnspr4, libnss3, libpango-1.0-0, libpangocairo-1.0-0, libx11-6, libx11-xcb1, libxcb1, libxcomposite1, libxdamage1, libxext6, libxfixes3, libxkbcommon0, libxkbcommon-x11-0, libxrandr2, libxshmfence1
Recommends: wmctrl
Description: Ghostex desktop application
 Ghostex provides native AI development workspaces, terminals, and project tools.
EOF
DEB="$OUTPUT/ghostex_${VERSION}_${DEB_ARCH}.deb"
# CDXC:Release 2026-10-22 WHY:
# The runner's dpkg-deb defaults to a zstd -19 data.tar.zst: the 10.29.0 x64
# DEB was 92.0 MB, where xz -9e holds the same files in about 77.5 MB. xz is
# also the member every dpkg reads (since 1.15.6), while zstd members need
# dpkg 1.21.18 or an Ubuntu-patched dpkg, so Debian 11 could not install the
# zstd package at all.
# CDXC:Release 2026-12-26 WHY:
# dpkg-deb -Zxz -z9 -Sextreme caps the LZMA2 dictionary at 64 MiB and exposes
# no BCJ filter, so LZMA2 cannot deduplicate shared Rust code across
# opt/ghostex/ghostex-gpui-runtime (233 MB) and opt/ghostex/gxserver/bin/gxserver
# (173 MB). Building an uncompressed .deb and compressing data.tar directly with
# a 384 MiB dictionary (plus --x86 BCJ on x64; --arm64 BCJ is omitted because
# ubuntu-22.04-arm builds with xz 5.2.5 and Ubuntu 22.04 / Debian 11 ARM64 hosts
# cannot decode filter 0x0A) shrinks v14.2.0 .deb by 12.19 MB on x64 (112.61 ->
# 100.42 MB) and 7.89 MB on arm64 (97.78 -> 89.90 MB). Packing needs ~4.0 GiB
# RAM on the 16 GiB CI runners; dpkg-deb -x needs ~386 MiB RAM (~7.7s x64,
# ~11.9s arm64).
DEB_WORK="$(mktemp -d)"
trap 'rm -rf "$DEB_WORK"' EXIT
mkdir -p "$DEB_WORK/ar"
dpkg-deb --build --root-owner-group -Znone "$PACKAGE_ROOT" "$DEB_WORK/uncompressed.deb"
(
	cd "$DEB_WORK/ar"
	ar x "$DEB_WORK/uncompressed.deb"
	if [[ -f control.tar ]]; then
		xz -9e -T1 control.tar
	elif [[ -f control.tar.zst ]]; then
		zstd -dc control.tar.zst | xz -9e -T1 -c >control.tar.xz
		rm -f control.tar.zst
	elif [[ -f control.tar.gz ]]; then
		gzip -dc control.tar.gz | xz -9e -T1 -c >control.tar.xz
		rm -f control.tar.gz
	fi
	[[ -f debian-binary && -f control.tar.xz && -f data.tar ]] || {
		echo "Unexpected dpkg-deb -Znone members in $DEB_WORK/ar: $(ls -1)" >&2
		exit 1
	}
	if [[ "$LINUX_ARCH" == "x64" ]]; then
		xz --x86 --lzma2=preset=9e,dict=384MiB -T1 data.tar
	else
		xz --lzma2=preset=9e,dict=384MiB -T1 data.tar
	fi
	rm -f "$DEB"
	ar rcD "$DEB" debian-binary control.tar.xz data.tar.xz
)
dpkg-deb --info "$DEB" >/dev/null
dpkg-deb --contents "$DEB" >/dev/null
release_gpui_assert_size_budget "$DEB"
release_gpui_write_manifest "$OUTPUT" "linux-deb-$LINUX_ARCH" "$VERSION" "$DEB"
printf 'Built Debian/Ubuntu %s release payload in %s\n' "$LINUX_ARCH" "$OUTPUT"
